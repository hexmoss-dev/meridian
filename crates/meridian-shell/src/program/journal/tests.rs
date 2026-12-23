use super::*;

#[test]
fn a_program_sends_a_hundred_lines_a_minute() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("socket");
    let journal = UnixDatagram::bind(&path).expect("a journal");
    journal.set_nonblocking(true).expect("read without waiting");
    let sender = connect(&path).expect("the journal reached");
    let log = ErrorLog::default();
    let start = Instant::now();
    let mut buffer = [0; 8192];
    let mut heard = Vec::new();
    for line in 0..150 {
        log.log_to(Some(&sender), "someone/x#2", &format!("line {line}"), start);
        // Drain per send so kernels with a small net.unix.max_dgram_qlen do not drop datagrams before read.
        while let Ok(length) = journal.recv(&mut buffer) {
            heard.push(String::from_utf8_lossy(&buffer[..length]).into_owned());
        }
    }
    assert_eq!(heard.len(), MAX_LINES + 1);
    assert_eq!(
        heard[0],
        "PRIORITY=6\nSYSLOG_IDENTIFIER=someone/x#2\nMESSAGE=line 0\n"
    );
    assert!(heard[MAX_LINES].ends_with(&format!("MESSAGE={LEFT_OUT}\n")));
    log.log_to(Some(&sender), "someone/x#2", "later", start + LINES_WITHIN);
    let length = journal.recv(&mut buffer).expect("a line a minute later");
    assert!(String::from_utf8_lossy(&buffer[..length]).ends_with("MESSAGE=later\n"));
}
