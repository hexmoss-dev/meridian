use super::*;

fn line(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_command_s_own_options_stay_behind() {
    assert_eq!(
        words(&line("window -j focus --socket /run/x.sock 3")),
        line("window focus 3")
    );
    assert_eq!(
        words(&line("workspace go 2 --output=DP-1 --json")),
        line("workspace go 2 --output DP-1")
    );
    assert_eq!(words(&line("quit --yes")), line("quit"));
    assert_eq!(
        words(&line("input type -- -j stays")),
        line("input type -j stays")
    );
}

#[test]
fn write_line_to_ignores_broken_pipe_and_propagates_other_errors() {
    struct Failing(ErrorKind);
    impl Write for Failing {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert!(write_line_to(&mut Failing(ErrorKind::BrokenPipe), "ok").is_ok());
    let err = write_line_to(&mut Failing(ErrorKind::PermissionDenied), "ok")
        .expect_err("non-BrokenPipe error propagates");
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
}
