use std::os::unix::net::UnixStream;

use super::*;

#[test]
fn dispatch_returns_none_after_compositor_disconnect() {
    let (client, server) = UnixStream::pair().expect("socket pair");
    let connection = Connection::from_socket(client).expect("wayland connection");
    let queue = connection.new_event_queue::<Heard>();
    let handle = queue.handle();
    let idle = Idle {
        connection,
        queue: RefCell::new(queue),
        heard: RefCell::default(),
        handle,
        notifier: None,
        power: None,
        inhibit: None,
        inhibitor: RefCell::default(),
        notifications: RefCell::default(),
        source: RefCell::default(),
    };
    drop(server);
    assert!(
        idle.dispatch().is_none(),
        "disconnect must end the readable source"
    );
}
