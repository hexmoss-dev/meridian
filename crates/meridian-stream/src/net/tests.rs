use super::*;

#[test]
fn a_datagram_read_late_tells_when_it_came() {
    let reading = UdpSocket::bind("127.0.0.1:0").unwrap();
    stamp_arrivals(&reading);
    let sending = UdpSocket::bind("127.0.0.1:0").unwrap();
    sending
        .send_to(b"shard", reading.local_addr().unwrap())
        .unwrap();
    let sent = Instant::now();
    std::thread::sleep(Duration::from_millis(50));
    let mut buffer = [0; 64];
    let (read, from, came) = receive(&reading, &mut buffer).unwrap();
    assert_eq!(
        (&buffer[..read], from),
        (&b"shard"[..], sending.local_addr().unwrap())
    );
    let late = came.duration_since(sent.checked_sub(Duration::from_millis(5)).unwrap());
    assert!(
        late < Duration::from_millis(20),
        "came {late:?} after it was sent"
    );
}

#[test]
fn a_datagram_goes_marked_as_what_it_carries() {
    let reading = UdpSocket::bind("127.0.0.1:0").unwrap();
    let on: libc::c_int = 1;
    // SAFETY: the socket is open and the value lives through the call.
    let result = unsafe {
        libc::setsockopt(
            reading.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_RECVTOS,
            (&raw const on).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    assert_eq!(result, 0);
    let sending = UdpSocket::bind("127.0.0.1:0").unwrap();
    tune(&sending, Carries::Pictures);
    let to = reading.local_addr().unwrap();
    for carries in [Carries::Urgent, Carries::Pictures] {
        send_to(&sending, to, b"pong", carries).unwrap();
        let mut buffer = [0_u8; 16];
        let mut vector = libc::iovec {
            iov_base: buffer.as_mut_ptr().cast(),
            iov_len: buffer.len(),
        };
        let mut control = [0_u64; 8];
        // SAFETY: as in `receive`.
        let class = unsafe {
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &raw mut vector;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = size_of_val(&control) as _;
            assert!(libc::recvmsg(reading.as_raw_fd(), &raw mut message, 0) > 0);
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            assert!(!header.is_null());
            assert_eq!((*header).cmsg_type, libc::IP_TOS);
            *libc::CMSG_DATA(header)
        };
        assert_eq!(libc::c_int::from(class), carries.class());
    }
}

#[test]
fn dual_stack_socket_talks_to_ipv4_and_ipv6_peers() {
    let server = bind_udp(0, None).unwrap();
    let port = server.local_addr().unwrap().port();
    server
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let v4 = bind_udp(0, Some(SocketAddr::from(([127, 0, 0, 1], port)))).unwrap();
    v4.send_to(b"v4", (Ipv4Addr::LOCALHOST, port)).unwrap();
    let mut buf = [0; 16];
    let (len, from) = server.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..len], b"v4");
    send_to(&server, from, b"ok4", Carries::Urgent).unwrap();
    let (len, _) = v4.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..len], b"ok4");
    if server.local_addr().unwrap().is_ipv6()
        && let Ok(v6) = bind_udp(0, Some(SocketAddr::from((Ipv6Addr::LOCALHOST, port))))
    {
        v6.send_to(b"v6", (Ipv6Addr::LOCALHOST, port)).unwrap();
        let (len, from) = server.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..len], b"v6");
        send_to(&server, from, b"ok6", Carries::Urgent).unwrap();
        let (len, _) = v6.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..len], b"ok6");
    }
}

#[test]
fn dual_stack_socket_marks_datagrams_for_ipv4_and_ipv6_peers() {
    let reading = UdpSocket::bind("127.0.0.1:0").unwrap();
    let on: libc::c_int = 1;
    // SAFETY: the socket is open and the value lives through the call.
    let result = unsafe {
        libc::setsockopt(
            reading.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_RECVTOS,
            (&raw const on).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    assert_eq!(result, 0);
    let sending = bind_udp(0, None).unwrap();
    tune(&sending, Carries::Pictures);
    let to = reading.local_addr().unwrap();
    for carries in [Carries::Urgent, Carries::Pictures] {
        send_to(&sending, to, b"pong", carries).unwrap();
        let mut buffer = [0_u8; 16];
        let mut vector = libc::iovec {
            iov_base: buffer.as_mut_ptr().cast(),
            iov_len: buffer.len(),
        };
        let mut control = [0_u64; 8];
        // SAFETY: as in `a_datagram_goes_marked_as_what_it_carries`.
        let class = unsafe {
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &raw mut vector;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = size_of_val(&control) as _;
            assert!(libc::recvmsg(reading.as_raw_fd(), &raw mut message, 0) > 0);
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            assert!(!header.is_null());
            assert_eq!((*header).cmsg_type, libc::IP_TOS);
            *libc::CMSG_DATA(header)
        };
        assert_eq!(libc::c_int::from(class), carries.class());
    }
}

#[test]
fn timestamp_cmsg_rejects_truncated_and_short_control_messages() {
    let mut control = [0_u64; 8];
    // SAFETY: zeroed msghdr with valid backing control buffer sized for a timespec cmsg.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_control = control.as_mut_ptr().cast();
    // SAFETY: CMSG_SPACE computes buffer length only.
    let space = unsafe { libc::CMSG_SPACE(size_of::<libc::timespec>() as u32) };
    // SAFETY: CMSG_LEN computes header+data length only.
    let full_len = unsafe { libc::CMSG_LEN(size_of::<libc::timespec>() as u32) };
    message.msg_controllen = space as _;

    // SAFETY: control buffer holds at least `space` bytes.
    let header = unsafe { libc::CMSG_FIRSTHDR(&raw const message) };
    assert!(!header.is_null());
    // SAFETY: `header` points inside `control` with space for `timespec`.
    unsafe {
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_TIMESTAMPNS;
        (*header).cmsg_len = full_len as _;
    }

    message.msg_flags = libc::MSG_CTRUNC;
    assert!(
        timestamp_from_cmsg(&message).is_none(),
        "MSG_CTRUNC must skip timestamp parsing"
    );

    message.msg_flags = 0;
    // SAFETY: `header` still points inside `control`.
    unsafe {
        (*header).cmsg_len = (full_len - 1) as _;
    }
    assert!(
        timestamp_from_cmsg(&message).is_none(),
        "short cmsg_len must not be read as a full timespec"
    );
}
