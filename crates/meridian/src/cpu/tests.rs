use super::*;

fn init_cgroup(path: &Path) {
    fs::create_dir_all(path).expect("create cgroup dir");
    fs::write(path.join("cgroup.subtree_control"), "cpu\n").expect("write subtree_control");
    fs::write(path.join("cpu.uclamp.min"), "25.00").expect("write uclamp");
}

fn read_clamp(path: &Path) -> String {
    fs::read_to_string(path.join("cpu.uclamp.min"))
        .expect("read uclamp")
        .trim()
        .to_owned()
}

fn target(cgroup: &str) -> Target {
    Target {
        unit: "app-shared.slice".to_owned(),
        cgroup: PathBuf::from(cgroup),
    }
}

#[test]
fn weigh_for_preserves_shared_ancestors_when_switching_between_cgroups() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let conn = zbus::blocking::connection::Builder::address(bus.address())
        .expect("bus address")
        .build()
        .expect("bus connection");

    let apps = dir.path().join("app.slice");
    let shared = apps.join("app-shared.slice");
    let scope_a = shared.join("a.scope");
    let worker_a = scope_a.join("worker");
    let scope_b = shared.join("b.scope");
    for path in [&apps, &shared, &scope_a, &worker_a, &scope_b] {
        init_cgroup(path);
    }

    let mut teller = Teller {
        bus: conn,
        apps: apps.clone(),
        slices: SlicePolicy::new(&dir.path().join("user")),
        saving: false,
        weighted: None,
    };

    teller.weigh_for(Some(target("app-shared.slice/a.scope")));
    assert_eq!(read_clamp(&apps), "50");
    assert_eq!(read_clamp(&shared), "50");
    assert_eq!(read_clamp(&scope_a), "50");

    teller.weigh_for(Some(target("app-shared.slice/b.scope")));
    assert_eq!(read_clamp(&scope_a), "25.00");
    assert_eq!(read_clamp(&shared), "50");
    assert_eq!(read_clamp(&scope_b), "50");
    assert_eq!(read_clamp(&apps), "50");

    teller.weigh_for(Some(target("app-shared.slice/a.scope")));
    teller.weigh_for(Some(target("app-shared.slice/a.scope/worker")));
    assert_eq!(read_clamp(&shared), "50");
    assert_eq!(read_clamp(&scope_a), "50");
    assert_eq!(read_clamp(&worker_a), "50");

    teller.weigh_for(Some(target("app-shared.slice/a.scope")));
    assert_eq!(read_clamp(&worker_a), "25.00");
    assert_eq!(read_clamp(&scope_a), "50");
    assert_eq!(read_clamp(&shared), "50");

    teller.weigh_for(None);
    for path in [&apps, &shared, &scope_a, &worker_a, &scope_b] {
        assert_eq!(read_clamp(path), "25.00");
    }
}
