use std::{net::Shutdown, os::unix::net::UnixStream};

use super::*;

#[test]
fn a_reply_is_abandoned_once_its_asker_hangs_up() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let reply = Reply::on(ours, |_| {});
    assert!(!reply.abandoned());
    theirs.shutdown(Shutdown::Write).unwrap();
    assert!(!reply.abandoned(), "only done writing");
    drop(theirs);
    assert!(reply.abandoned());
    assert!(!Reply::new(|_| {}).abandoned());
}
