use std::{
    cell::RefCell,
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

use rustix::io::Errno;
use zeroize::Zeroizing;

use super::{
    pipe::{MAX_CONCURRENT_READS, append_bounded},
    *,
};

#[test]
fn copied_files_round_trip() {
    let files = ClipboardFiles {
        uris: vec![
            "file:///tmp/a.txt".to_owned(),
            "file:///tmp/b%20c".to_owned(),
        ],
        cut: true,
    };
    let encoded = format_copied_files(&files);
    assert_eq!(parse_copied_files(&encoded), Some(files));

    let list = format_uri_list(&["file:///tmp/a.txt".to_owned()]);
    assert_eq!(
        files_as_text(&[
            "file:///home/me/%D0%9A%D0%B0%D1%80%D1%82%D0%B8%D0%BD%D0%BA%D0%B8".to_owned(),
            "sftp://host/b%20c".to_owned(),
            "file:///tmp/%FF".to_owned(),
        ]),
        "/home/me/Картинки\nsftp://host/b%20c\nfile:///tmp/%FF"
    );
    assert_eq!(
        parse_uri_list(&list),
        Some(ClipboardFiles {
            uris: vec!["file:///tmp/a.txt".to_owned()],
            cut: false,
        })
    );
}

#[test]
fn text_mime_selection_and_pipe_round_trip() {
    assert_eq!(
        first_text_type(&[
            "text/plain".to_owned(),
            "text/plain;charset=utf-8".to_owned()
        ]),
        Some("text/plain;charset=utf-8")
    );
    assert_eq!(
        first_text_type(&["UTF8_STRING".to_owned()]),
        Some("UTF8_STRING")
    );
    assert_eq!(first_text_type(&["image/png".to_owned()]), None);
    assert_eq!(decode_utf8(b"hello"), "hello");

    let mut looping = meridian_loop::Loop::new().expect("loop");
    let (read, write) = pipe_with(PipeFlags::CLOEXEC).expect("pipe");
    meridian_loop::write_fd(write, Arc::from(&b"primary-text"[..]));
    let mut buf = Vec::new();
    while buf.len() < b"primary-text".len() {
        looping.turn(Some(Duration::from_millis(50))).expect("turn");
        let mut tmp = [0_u8; 64];
        match rustix::io::read(&read, &mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(Errno::AGAIN | Errno::INTR) => {}
            Err(err) => panic!("read failed: {err}"),
        }
    }
    assert_eq!(decode_utf8(&buf), "primary-text");
}

fn turn_for(looping: &mut meridian_loop::Loop, long: Duration) {
    let until = Instant::now() + long;
    while Instant::now() < until {
        looping.turn(Some(Duration::from_millis(5))).expect("turn");
    }
}

#[test]
fn append_bounded_caps_growth_and_rejects_limit_overflow() {
    let mut pasted = Zeroizing::new(Vec::new());
    assert!(append_bounded(&mut pasted, &[1; 60], 100));
    assert!(append_bounded(&mut pasted, &[2; 40], 100));
    assert_eq!(pasted.len(), 100);
    assert!(
        pasted.capacity() <= 100,
        "capacity must never grow past the configured byte limit"
    );
    assert!(!append_bounded(&mut pasted, &[3], 100));
    assert_eq!(pasted.len(), 100);
}

#[test]
fn read_pipe_invokes_done_with_none_on_cap_drop_and_registration_error() {
    let mut looping = meridian_loop::Loop::new().expect("loop");

    // Exceeding max_bytes aborts with None.
    let (read, write) = pipe_with(PipeFlags::CLOEXEC).expect("pipe");
    let capped = Rc::new(RefCell::new(Vec::new()));
    let capped_done = Rc::clone(&capped);
    let _source = read_pipe(read, "test", 128, move |bytes| {
        capped_done.borrow_mut().push(bytes.map(<[u8]>::to_vec));
    })
    .expect("pipe registered");
    let _ = rustix::io::write(&write, &[b'x'; 200]);
    turn_for(&mut looping, Duration::from_millis(20));
    assert_eq!(*capped.borrow(), [None]);

    // Dropping an active Source before EOF invokes done(None) once.
    let (read, _write) = pipe_with(PipeFlags::CLOEXEC).expect("pipe");
    let dropped = Rc::new(RefCell::new(Vec::new()));
    let dropped_done = Rc::clone(&dropped);
    let source = read_pipe(read, "test", 128, move |bytes| {
        dropped_done.borrow_mut().push(bytes.map(<[u8]>::to_vec));
    })
    .expect("pipe registered");
    drop(source);
    assert_eq!(*dropped.borrow(), [None]);

    // Failing meridian_loop::readable (regular file rejected by epoll) invokes done(None).
    let regular: OwnedFd = tempfile::tempfile().expect("temp file").into();
    let failed = Rc::new(RefCell::new(Vec::new()));
    let failed_done = Rc::clone(&failed);
    let source = read_pipe(regular, "test", 128, move |bytes| {
        failed_done.borrow_mut().push(bytes.map(<[u8]>::to_vec));
    });
    assert!(source.is_none());
    assert_eq!(*failed.borrow(), [None]);
}

#[test]
fn push_active_read_preserves_concurrent_reads_and_evicts_oldest_over_limit() {
    let mut looping = meridian_loop::Loop::new().expect("loop");
    let mut queue = VecDeque::new();

    let start_read = |results: &Rc<RefCell<Vec<Option<Vec<u8>>>>>| {
        let (read, write) = pipe_with(PipeFlags::CLOEXEC).expect("pipe");
        let done = Rc::new(Cell::new(false));
        let mark = Rc::clone(&done);
        let out = Rc::clone(results);
        let source = read_pipe(read, "test", 128, move |bytes| {
            mark.set(true);
            out.borrow_mut().push(bytes.map(<[u8]>::to_vec));
        })
        .expect("pipe registered");
        (
            ActiveRead {
                done,
                _source: source,
            },
            write,
        )
    };

    // Two concurrent reads both stay alive and deliver their payloads.
    let first_out = Rc::new(RefCell::new(Vec::new()));
    let second_out = Rc::new(RefCell::new(Vec::new()));
    let (first, first_write) = start_read(&first_out);
    let (second, second_write) = start_read(&second_out);
    assert!(push_active_read(&mut queue, Some(first)).is_empty());
    assert!(push_active_read(&mut queue, Some(second)).is_empty());
    assert_eq!(queue.len(), 2);
    assert!(first_out.borrow().is_empty());
    assert!(second_out.borrow().is_empty());

    let _ = rustix::io::write(&first_write, b"first");
    drop(first_write);
    let _ = rustix::io::write(&second_write, b"second");
    drop(second_write);
    turn_for(&mut looping, Duration::from_millis(20));
    assert_eq!(*first_out.borrow(), [Some(b"first".to_vec())]);
    assert_eq!(*second_out.borrow(), [Some(b"second".to_vec())]);

    // Pushing past MAX_CONCURRENT_READS evicts only the oldest in-flight read.
    let mut writers = Vec::new();
    let mut outs = Vec::new();
    for _ in 0..MAX_CONCURRENT_READS {
        let out = Rc::new(RefCell::new(Vec::new()));
        let (active, writer) = start_read(&out);
        let evicted = push_active_read(&mut queue, Some(active));
        drop(evicted);
        writers.push(writer);
        outs.push(out);
    }
    assert_eq!(queue.len(), MAX_CONCURRENT_READS);

    let extra_out = Rc::new(RefCell::new(Vec::new()));
    let (extra, extra_writer) = start_read(&extra_out);
    let evicted = push_active_read(&mut queue, Some(extra));
    assert_eq!(evicted.len(), 1);
    drop(evicted);
    assert_eq!(*outs[0].borrow(), [None]);
    for out in &outs[1..] {
        assert!(out.borrow().is_empty());
    }
    assert!(extra_out.borrow().is_empty());

    drop(writers);
    drop(extra_writer);
    queue.clear();
}
