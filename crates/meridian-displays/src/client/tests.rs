use std::{
    collections::HashMap,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::Duration,
};

use wayland_client::{
    Connection,
    protocol::{wl_callback, wl_display, wl_registry},
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_head_v1, zwlr_output_manager_v1,
};

use crate::protocols::hdr::{meridian_hdr_display_v1, meridian_hdr_manager_v1};

use super::Outputs;

const WL_DISPLAY_ID: u32 = 1;
const GLOBAL_OUTPUT_MANAGER: u32 = 1;
const GLOBAL_HDR_MANAGER: u32 = 2;
const INITIAL_HEAD_ID: u32 = 0xFF00_0000;
const HOTPLUG_HEAD_ID: u32 = 0xFF00_0001;
const SERVER_WAIT: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
enum SetBehavior {
    Accept,
    ClampUnchanged,
    Fail,
    SilentNoop,
}

enum ServerCommand {
    Hotplug(&'static str, mpsc::Sender<()>),
    Stop,
}

struct ServerReport {
    set_enabled_calls: usize,
    timed_out: bool,
}

struct WireWriter(Vec<u8>);

impl WireWriter {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn message(&mut self, object_id: u32, opcode: u16, payload: impl FnOnce(&mut Vec<u8>)) {
        let start = self.0.len();
        self.0.extend_from_slice(&object_id.to_ne_bytes());
        self.0.extend_from_slice(&0u32.to_ne_bytes());
        payload(&mut self.0);
        let size = u32::try_from(self.0.len() - start).expect("message size fits in u32");
        let header = (size << 16) | u32::from(opcode);
        self.0[start + 4..start + 8].copy_from_slice(&header.to_ne_bytes());
    }

    fn flush_to(&mut self, stream: &mut UnixStream) -> io::Result<()> {
        stream.write_all(&self.0)?;
        self.0.clear();
        Ok(())
    }
}

fn push_u32(buf: &mut Vec<u8>, value: u32) {
    buf.extend_from_slice(&value.to_ne_bytes());
}

fn push_str(buf: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    let len = u32::try_from(bytes.len() + 1).expect("string length fits in u32");
    push_u32(buf, len);
    buf.extend_from_slice(bytes);
    buf.push(0);
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn read_u32(payload: &[u8], offset: &mut usize) -> u32 {
    let word = u32::from_ne_bytes(payload[*offset..*offset + 4].try_into().expect("u32 word"));
    *offset += 4;
    word
}

fn read_str(payload: &[u8], offset: &mut usize) -> String {
    let len = read_u32(payload, offset) as usize;
    let end = *offset + len;
    let raw = &payload[*offset..end.saturating_sub(1)];
    *offset = (*offset + len).next_multiple_of(4);
    String::from_utf8_lossy(raw).into_owned()
}

fn read_message(stream: &mut UnixStream) -> io::Result<Option<(u32, u16, Vec<u8>)>> {
    let mut header = [0u8; 8];
    match stream.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let object_id = u32::from_ne_bytes(header[0..4].try_into().expect("header id"));
    let word = u32::from_ne_bytes(header[4..8].try_into().expect("header word"));
    let size = (word >> 16) as usize;
    let opcode = (word & 0xFFFF) as u16;
    let mut payload = vec![0u8; size.saturating_sub(8)];
    stream.read_exact(&mut payload)?;
    Ok(Some((object_id, opcode, payload)))
}

struct MockServer {
    stream: UnixStream,
    out: WireWriter,
    registry_id: Option<u32>,
    manager_id: Option<u32>,
    hdr_manager_id: Option<u32>,
    hdr_displays: HashMap<u32, String>,
    hdr_enabled: HashMap<String, bool>,
    set_behavior: SetBehavior,
    set_enabled_calls: usize,
    serial: u32,
    get_display_tx: mpsc::Sender<String>,
}

impl MockServer {
    fn new(
        stream: UnixStream,
        initial_hdr: bool,
        set_behavior: SetBehavior,
        get_display_tx: mpsc::Sender<String>,
    ) -> Self {
        let mut hdr_enabled = HashMap::new();
        hdr_enabled.insert("DP-1".to_owned(), initial_hdr);
        Self {
            stream,
            out: WireWriter::new(),
            registry_id: None,
            manager_id: None,
            hdr_manager_id: None,
            hdr_displays: HashMap::new(),
            hdr_enabled,
            set_behavior,
            set_enabled_calls: 0,
            serial: 0,
            get_display_tx,
        }
    }

    fn send_head(&mut self, head_id: u32, name: &str) -> io::Result<()> {
        let manager_id = self.manager_id.expect("manager bound");
        self.serial += 1;
        let serial = self.serial;
        self.out
            .message(manager_id, zwlr_output_manager_v1::EVT_HEAD_OPCODE, |p| {
                push_u32(p, head_id);
            });
        self.out
            .message(head_id, zwlr_output_head_v1::EVT_NAME_OPCODE, |p| {
                push_str(p, name);
            });
        self.out
            .message(head_id, zwlr_output_head_v1::EVT_ENABLED_OPCODE, |p| {
                push_u32(p, 1);
            });
        self.out
            .message(manager_id, zwlr_output_manager_v1::EVT_DONE_OPCODE, |p| {
                push_u32(p, serial);
            });
        self.out.flush_to(&mut self.stream)
    }

    fn send_hdr_state(&mut self, display_id: u32, enabled: bool) -> io::Result<()> {
        self.out.message(
            display_id,
            meridian_hdr_display_v1::EVT_CAPABLE_OPCODE,
            |p| {
                push_u32(p, 1);
            },
        );
        self.out.message(
            display_id,
            meridian_hdr_display_v1::EVT_ENABLED_OPCODE,
            |p| {
                push_u32(p, u32::from(enabled));
            },
        );
        self.out.message(
            display_id,
            meridian_hdr_display_v1::EVT_TEN_BIT_CAPABLE_OPCODE,
            |p| push_u32(p, 1),
        );
        self.out.message(
            display_id,
            meridian_hdr_display_v1::EVT_TEN_BIT_OPCODE,
            |p| {
                push_u32(p, 0);
            },
        );
        self.out
            .message(display_id, meridian_hdr_display_v1::EVT_DONE_OPCODE, |_| {});
        self.out.flush_to(&mut self.stream)
    }

    fn handle_message(&mut self, object_id: u32, opcode: u16, payload: &[u8]) -> io::Result<()> {
        if object_id == WL_DISPLAY_ID {
            return self.handle_display(opcode, payload);
        }
        if self.registry_id == Some(object_id) && opcode == wl_registry::REQ_BIND_OPCODE {
            return self.handle_bind(payload);
        }
        if self.hdr_manager_id == Some(object_id)
            && opcode == meridian_hdr_manager_v1::REQ_GET_DISPLAY_OPCODE
        {
            return self.handle_get_display(payload);
        }
        if let Some(name) = self.hdr_displays.get(&object_id).cloned()
            && opcode == meridian_hdr_display_v1::REQ_SET_ENABLED_OPCODE
        {
            return self.handle_set_enabled(object_id, &name, payload);
        }
        Ok(())
    }

    fn handle_display(&mut self, opcode: u16, payload: &[u8]) -> io::Result<()> {
        let mut offset = 0;
        match opcode {
            wl_display::REQ_SYNC_OPCODE => {
                let callback_id = read_u32(payload, &mut offset);
                self.out
                    .message(callback_id, wl_callback::EVT_DONE_OPCODE, |p| {
                        push_u32(p, 0);
                    });
                self.out
                    .message(WL_DISPLAY_ID, wl_display::EVT_DELETE_ID_OPCODE, |p| {
                        push_u32(p, callback_id);
                    });
                self.out.flush_to(&mut self.stream)?;
            }
            wl_display::REQ_GET_REGISTRY_OPCODE => {
                let registry_id = read_u32(payload, &mut offset);
                self.registry_id = Some(registry_id);
                self.out
                    .message(registry_id, wl_registry::EVT_GLOBAL_OPCODE, |p| {
                        push_u32(p, GLOBAL_OUTPUT_MANAGER);
                        push_str(p, "zwlr_output_manager_v1");
                        push_u32(p, 4);
                    });
                self.out
                    .message(registry_id, wl_registry::EVT_GLOBAL_OPCODE, |p| {
                        push_u32(p, GLOBAL_HDR_MANAGER);
                        push_str(p, "meridian_hdr_manager_v1");
                        push_u32(p, 3);
                    });
                self.out.flush_to(&mut self.stream)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_bind(&mut self, payload: &[u8]) -> io::Result<()> {
        let mut offset = 0;
        let name = read_u32(payload, &mut offset);
        let _interface = read_str(payload, &mut offset);
        let _version = read_u32(payload, &mut offset);
        let id = read_u32(payload, &mut offset);
        match name {
            GLOBAL_OUTPUT_MANAGER => {
                self.manager_id = Some(id);
                self.send_head(INITIAL_HEAD_ID, "DP-1")?;
            }
            GLOBAL_HDR_MANAGER => {
                self.hdr_manager_id = Some(id);
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_get_display(&mut self, payload: &[u8]) -> io::Result<()> {
        let mut offset = 0;
        let display_id = read_u32(payload, &mut offset);
        let name = read_str(payload, &mut offset);
        let enabled = self.hdr_enabled.get(&name).copied().unwrap_or(false);
        self.hdr_displays.insert(display_id, name.clone());
        let _ = self.get_display_tx.send(name);
        self.send_hdr_state(display_id, enabled)
    }

    fn handle_set_enabled(
        &mut self,
        display_id: u32,
        name: &str,
        payload: &[u8],
    ) -> io::Result<()> {
        let mut offset = 0;
        let wanted = read_u32(payload, &mut offset) != 0;
        self.set_enabled_calls += 1;
        let current = self.hdr_enabled.get(name).copied().unwrap_or(false);
        match self.set_behavior {
            SetBehavior::Accept => {
                self.hdr_enabled.insert(name.to_owned(), wanted);
                self.send_hdr_state(display_id, wanted)
            }
            SetBehavior::ClampUnchanged => self.send_hdr_state(display_id, current),
            SetBehavior::Fail => {
                self.out.message(
                    display_id,
                    meridian_hdr_display_v1::EVT_FAILED_OPCODE,
                    |_| {},
                );
                self.out.flush_to(&mut self.stream)
            }
            SetBehavior::SilentNoop => Ok(()),
        }
    }
}

struct ServerHandle {
    commands: mpsc::Sender<ServerCommand>,
    get_display_rx: mpsc::Receiver<String>,
    thread: thread::JoinHandle<ServerReport>,
}

fn spawn_mock_server(
    initial_hdr: bool,
    set_behavior: SetBehavior,
    abort_on_idle: bool,
) -> (Outputs, ServerHandle) {
    let (client_sock, server_sock) = UnixStream::pair().expect("unix socket pair");
    server_sock
        .set_read_timeout(Some(if abort_on_idle {
            SERVER_WAIT
        } else {
            Duration::from_millis(20)
        }))
        .expect("set read timeout");
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (get_display_tx, get_display_rx) = mpsc::channel();
    let thread = thread::spawn(move || {
        let mut server = MockServer::new(server_sock, initial_hdr, set_behavior, get_display_tx);
        let mut timed_out = false;
        loop {
            while let Ok(command) = cmd_rx.try_recv() {
                match command {
                    ServerCommand::Hotplug(name, sent) => {
                        let _ = server.send_head(HOTPLUG_HEAD_ID, name);
                        let _ = sent.send(());
                    }
                    ServerCommand::Stop => {
                        return ServerReport {
                            set_enabled_calls: server.set_enabled_calls,
                            timed_out,
                        };
                    }
                }
            }
            match read_message(&mut server.stream) {
                Ok(Some((object_id, opcode, payload))) => {
                    if server.handle_message(object_id, opcode, &payload).is_err() {
                        break;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if abort_on_idle && server.set_enabled_calls > 0 {
                        timed_out = true;
                        break;
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
        ServerReport {
            set_enabled_calls: server.set_enabled_calls,
            timed_out,
        }
    });
    let connection = Connection::from_socket(client_sock).expect("wayland connection from socket");
    let outputs = Outputs::connect_to(connection).expect("connect to mock server");
    let initial = get_display_rx
        .recv_timeout(SERVER_WAIT)
        .expect("initial get_display");
    assert_eq!(initial, "DP-1");
    (
        outputs,
        ServerHandle {
            commands: cmd_tx,
            get_display_rx,
            thread,
        },
    )
}

#[test]
fn dispatch_flushes_get_display_for_hotplugged_head() {
    let (mut outputs, server) = spawn_mock_server(false, SetBehavior::Accept, false);
    let (sent_tx, sent_rx) = mpsc::channel();
    server
        .commands
        .send(ServerCommand::Hotplug("HDMI-A-1", sent_tx))
        .expect("send hotplug");
    sent_rx.recv_timeout(SERVER_WAIT).expect("hotplug written");
    assert!(outputs.dispatch().expect("dispatch succeeds"));
    let requested = server.get_display_rx.recv_timeout(SERVER_WAIT);
    assert_eq!(
        requested.ok().as_deref(),
        Some("HDMI-A-1"),
        "dispatch must flush queued get_display requests immediately"
    );
    drop(outputs);
    let _ = server.commands.send(ServerCommand::Stop);
    server.thread.join().expect("server thread");
}

#[test]
fn set_hdr_returns_false_when_done_reports_unchanged_state() {
    let (mut outputs, server) = spawn_mock_server(false, SetBehavior::ClampUnchanged, true);
    let outcome = outputs.set_hdr("DP-1", true);
    drop(outputs);
    let _ = server.commands.send(ServerCommand::Stop);
    let report = server.thread.join().expect("server thread");
    assert!(!report.timed_out, "set_hdr must not hang on unchanged Done");
    assert_eq!(outcome.ok(), Some(false));
}

#[test]
fn set_hdr_short_circuits_when_state_already_matches() {
    let (mut outputs, server) = spawn_mock_server(true, SetBehavior::SilentNoop, true);
    let outcome = outputs.set_hdr("DP-1", true);
    drop(outputs);
    let _ = server.commands.send(ServerCommand::Stop);
    let report = server.thread.join().expect("server thread");
    assert!(!report.timed_out, "set_hdr must not hang on matching state");
    assert_eq!(outcome.ok(), Some(true));
    assert_eq!(report.set_enabled_calls, 0);
}

#[test]
fn set_hdr_accepts_and_reports_failed() {
    let (mut outputs, server) = spawn_mock_server(false, SetBehavior::Accept, true);
    assert!(outputs.set_hdr("DP-1", true).expect("set_hdr accepted"));
    assert!(outputs.heads()[0].hdr);
    drop(outputs);
    let _ = server.commands.send(ServerCommand::Stop);
    let report = server.thread.join().expect("server thread");
    assert!(!report.timed_out);
    assert_eq!(report.set_enabled_calls, 1);

    let (mut outputs, server) = spawn_mock_server(false, SetBehavior::Fail, true);
    assert!(
        !outputs
            .set_hdr("DP-1", true)
            .expect("set_hdr failed cleanly")
    );
    assert!(!outputs.heads()[0].hdr);
    drop(outputs);
    let _ = server.commands.send(ServerCommand::Stop);
    let report = server.thread.join().expect("server thread");
    assert!(!report.timed_out);
    assert_eq!(report.set_enabled_calls, 1);
}
