use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use meridian_paired::{DeviceKind, PairedStore};

use super::*;

fn process_cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("read /proc/self/stat");
    let after_comm = stat.rsplit_once(')').expect("comm terminator").1;
    let mut fields = after_comm.split_whitespace();
    let utime: u64 = fields.nth(11).expect("utime").parse().expect("parse utime");
    let stime: u64 = fields.next().expect("stime").parse().expect("parse stime");
    utime + stime
}

#[test]
fn config_watcher_stays_idle_and_applies_live_updates() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = Store::at(root.path());
    store
        .update::<Connectivity>(|cfg| {
            cfg.enabled = false;
            cfg.device_name = "Before".to_owned();
        })
        .expect("write initial connectivity config");

    let mut main_loop = Loop::new().expect("create main loop");
    let initial = store.get::<Connectivity>();
    let options = ServiceOptions {
        store: PairedStore::in_directory(root.path().join("paired")),
        config: initial,
        device_kind: DeviceKind::Desktop,
        bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
        enable_mdns: false,
        enable_tailscale_probe: false,
    };
    let service = start_on_current_loop(options, true).expect("start service");
    let _watcher = spawn_config_watcher(&store, service.clone(), None);

    let update_store = store.clone();
    let check_service = service.clone();
    let ticks_before = process_cpu_ticks();
    let cpu_delta = std::rc::Rc::new(std::cell::Cell::new(0_u64));
    let cpu_delta_out = Rc::clone(&cpu_delta);
    let updated_name = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let updated_name_out = Rc::clone(&updated_name);

    meridian_loop::spawn(async move {
        async_io::Timer::after(Duration::from_millis(300)).await;
        cpu_delta_out.set(process_cpu_ticks().saturating_sub(ticks_before));

        update_store
            .update::<Connectivity>(|cfg| {
                cfg.device_name = "After".to_owned();
            })
            .expect("update connectivity config");

        for _ in 0..40 {
            if check_service.device_name() == "After" {
                break;
            }
            async_io::Timer::after(Duration::from_millis(25)).await;
        }
        *updated_name_out.borrow_mut() = check_service.device_name();
        check_service.shutdown();
    });

    main_loop.run().expect("run loop");
    assert!(
        cpu_delta.get() < 10,
        "idle config watcher burned {} CPU ticks (~{}ms) in 300ms wall time",
        cpu_delta.get(),
        cpu_delta.get() * 10
    );
    assert_eq!(updated_name.borrow().as_str(), "After");
}
