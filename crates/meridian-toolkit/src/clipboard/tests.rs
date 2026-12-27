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

fn spawn_clipboard_stub_display() -> Display {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    fn write_wl_string(buf: &mut Vec<u8>, text: &str) {
        let len = text.len() + 1;
        let padded = (len + 3) & !3;
        buf.extend_from_slice(&u32::try_from(len).expect("len").to_ne_bytes());
        buf.extend_from_slice(text.as_bytes());
        buf.resize(buf.len() + (padded - text.len()), 0);
    }

    fn write_global(stream: &mut UnixStream, reg: u32, name: u32, iface: &str, ver: u32) {
        let mut payload = Vec::new();
        payload.extend_from_slice(&name.to_ne_bytes());
        write_wl_string(&mut payload, iface);
        payload.extend_from_slice(&ver.to_ne_bytes());
        let size = u32::try_from(8 + payload.len()).expect("size");
        let mut msg = Vec::with_capacity(size as usize);
        msg.extend_from_slice(&reg.to_ne_bytes());
        msg.extend_from_slice(&(size << 16).to_ne_bytes());
        msg.extend_from_slice(&payload);
        let _ = stream.write_all(&msg);
    }

    let (client_sock, mut server_sock) = UnixStream::pair().expect("pair");
    std::thread::spawn(move || {
        let mut hdr = [0_u8; 8];
        let mut payload = Vec::new();
        while server_sock.read_exact(&mut hdr).is_ok() {
            let obj = u32::from_ne_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
            let word = u32::from_ne_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            let size = (word >> 16) as usize;
            let op = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server_sock.read_exact(&mut payload).is_err() {
                break;
            }
            if obj == 1 && op == 1 && payload.len() >= 4 {
                let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                for (name, iface, ver) in [
                    (1, "wl_compositor", 4),
                    (2, "xdg_wm_base", 3),
                    (3, "meridian_canvas_manager_v1", 1),
                    (4, "wl_seat", 5),
                    (5, "wl_data_device_manager", 3),
                    (6, "zwp_primary_selection_device_manager_v1", 1),
                ] {
                    write_global(&mut server_sock, reg, name, iface, ver);
                }
            } else if obj == 1 && op == 0 && payload.len() >= 4 {
                let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let mut reply = Vec::with_capacity(24);
                reply.extend_from_slice(&cb.to_ne_bytes());
                reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                reply.extend_from_slice(&0_u32.to_ne_bytes());
                reply.extend_from_slice(&1_u32.to_ne_bytes());
                reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                reply.extend_from_slice(&cb.to_ne_bytes());
                let _ = server_sock.write_all(&reply);
            }
        }
    });
    Display::from_socket(client_sock).expect("display")
}

#[test]
fn external_selection_clears_stale_own_clipboard_cache_and_paste_prefers_own_text() {
    use std::sync::{Arc, Mutex};
    use wayland_client::{
        Dispatch,
        protocol::{
            wl_data_device::{self, WlDataDevice},
            wl_data_offer::WlDataOffer,
        },
    };
    use wayland_protocols::wp::primary_selection::zv1::client::{
        zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
        zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let display = spawn_clipboard_stub_display();
    let shared = display.shared();
    let told = Arc::new(Mutex::new(crate::surface::Told::default()));
    let surface = shared
        .globals
        .compositor
        .create_surface(&shared.handle, Arc::clone(&told));
    let device = shared
        .heard
        .borrow()
        .clipboard
        .device
        .clone()
        .expect("data device");
    let primary_device = shared
        .heard
        .borrow()
        .clipboard
        .primary_device
        .clone()
        .expect("primary device");

    // Populate own_text without an active server offer and verify paste() delivers it immediately.
    {
        let mut heard = shared.heard.borrow_mut();
        heard.keys.focus = Some(surface.clone());
        heard.clipboard.own_text = Some("fast-copy".to_owned());
        heard.clipboard.primary_own_text = Some("fast-primary".to_owned());
    }
    display.paste();
    let pasted: Vec<String> = told
        .lock()
        .expect("told")
        .input
        .drain(..)
        .filter_map(|(input, _)| match input {
            crate::seat::Input::Pasted(secret) => Some(secret.as_str().to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(pasted, vec!["fast-copy"]);

    // An external Selection { id: Some(offer) } while source is None must clear stale own caches.
    let external_offer = WlDataOffer::inert(shared.connection.backend().downgrade());
    let external_primary =
        ZwpPrimarySelectionOfferV1::inert(shared.connection.backend().downgrade());
    {
        let mut heard = shared.heard.borrow_mut();
        heard.clipboard.source = None;
        heard.clipboard.primary_source = None;
        heard.clipboard.own_text = Some("stale-copy".to_owned());
        heard.clipboard.own_files = Some(ClipboardFiles {
            uris: vec!["file:///tmp/a".to_owned()],
            cut: false,
        });
        heard.clipboard.own_image = Some(ClipboardImage {
            mime: "image/png".to_owned(),
            bytes: vec![1, 2, 3],
        });
        heard.clipboard.primary_own_text = Some("stale-primary".to_owned());

        <crate::display::Heard as Dispatch<WlDataDevice, ()>>::event(
            &mut heard,
            &device,
            wl_data_device::Event::Selection {
                id: Some(external_offer),
            },
            &(),
            &shared.connection,
            &shared.handle,
        );
        <crate::display::Heard as Dispatch<ZwpPrimarySelectionDeviceV1, ()>>::event(
            &mut heard,
            &primary_device,
            zwp_primary_selection_device_v1::Event::Selection {
                id: Some(external_primary),
            },
            &(),
            &shared.connection,
            &shared.handle,
        );
        assert!(heard.clipboard.own_text.is_none());
        assert!(heard.clipboard.own_files.is_none());
        assert!(heard.clipboard.own_image.is_none());
        assert!(heard.clipboard.primary_own_text.is_none());
        assert!(heard.clipboard_files_lost);
    }
}
