use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;

fn proc_state(pid: u32) -> char {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("read proc stat");
    let after_comm = stat.rsplit_once(") ").expect("comm delimiter").1;
    after_comm.chars().next().expect("process state")
}

#[test]
fn while_stopped_waits_for_child_stop_and_resumes_on_panic() {
    let mut command = Command::new("sh");
    command.args(["-c", "echo ready; while :; do :; done"]);
    let client = Client::start(command, None);
    client.wait_for("ready");
    let pid = client.id();

    for round in 0..50 {
        let state = client.while_stopped(|| proc_state(pid));
        assert_eq!(state, 'T', "round {round}: child was not stopped yet");
    }

    let panicked = catch_unwind(AssertUnwindSafe(|| {
        client.while_stopped(|| panic!("stop guard check"));
    }));
    assert!(panicked.is_err());
    wait_until("child resumed after panic", || proc_state(pid) != 'T');
}
