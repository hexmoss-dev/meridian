use std::io::ErrorKind;

use super::*;

struct FlakyWriter {
    written: Vec<u8>,
    max_chunk: usize,
    fail_next: Option<ErrorKind>,
}

impl FlakyWriter {
    fn new(max_chunk: usize) -> Self {
        Self {
            written: Vec::new(),
            max_chunk,
            fail_next: None,
        }
    }
}

impl Write for FlakyWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(kind) = self.fail_next.take() {
            return Err(io::Error::from(kind));
        }
        if self.max_chunk == 0 {
            return Err(io::Error::from(ErrorKind::WouldBlock));
        }
        let take = buf.len().min(self.max_chunk);
        self.written.extend_from_slice(&buf[..take]);
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn write_queue_buffers_partial_and_wouldblock_writes_without_truncation() {
    let mut queue = WriteQueue::default();
    let mut writer = FlakyWriter::new(0);

    assert_eq!(
        queue.enqueue(&mut writer, b"{\"ok\":true}\n"),
        QueueState::Pending
    );
    assert_eq!(
        queue.enqueue(&mut writer, b"{\"event\":\"one\"}\n"),
        QueueState::Pending
    );
    assert_eq!(writer.written, b"");

    writer.max_chunk = 5;
    writer.fail_next = Some(ErrorKind::Interrupted);
    assert_eq!(queue.flush(&mut writer), QueueState::Drained);
    assert_eq!(writer.written, b"{\"ok\":true}\n{\"event\":\"one\"}\n");
}

#[test]
fn write_queue_closes_on_cap_overflow_and_hard_error() {
    let mut capped = WriteQueue::default();
    let mut blocked = FlakyWriter::new(0);
    let chunk = vec![b'a'; MAX_OUTBOUND];
    assert_eq!(capped.enqueue(&mut blocked, &chunk), QueueState::Pending);
    assert_eq!(capped.enqueue(&mut blocked, b"x"), QueueState::Closed);
    assert!(capped.buf.is_empty());
    assert_eq!(capped.enqueue(&mut blocked, b"y"), QueueState::Closed);

    let mut errored = WriteQueue::default();
    let mut broken = FlakyWriter::new(16);
    broken.fail_next = Some(ErrorKind::BrokenPipe);
    assert_eq!(errored.enqueue(&mut broken, b"hello"), QueueState::Closed);
}

#[test]
fn nonblocking_socket_drains_large_burst_via_write_queue() {
    let (mut server, mut client) = UnixStream::pair().expect("socket pair");
    server.set_nonblocking(true).expect("nonblocking server");
    client.set_nonblocking(true).expect("nonblocking client");

    let mut queue = WriteQueue::default();
    let line = format!("{{\"event\":\"burst\",\"pad\":\"{}\"}}\n", "z".repeat(4096));
    let mut expected = Vec::new();
    let mut hit_pending = false;
    for _ in 0..256 {
        expected.extend_from_slice(line.as_bytes());
        match queue.enqueue(&mut server, line.as_bytes()) {
            QueueState::Pending => hit_pending = true,
            QueueState::Drained => {}
            QueueState::Closed => panic!("queue closed unexpectedly"),
        }
    }
    assert!(hit_pending, "burst should exercise WouldBlock buffering");

    let mut received = Vec::new();
    let mut buf = [0_u8; 8192];
    while received.len() < expected.len() {
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => received.extend_from_slice(&buf[..n]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("read failed: {error}"),
        }
        assert_ne!(queue.flush(&mut server), QueueState::Closed);
    }
    assert_eq!(received, expected);
}
