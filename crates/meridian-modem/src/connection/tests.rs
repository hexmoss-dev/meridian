use super::*;

fn gsm(path: &str, sim: Option<&str>) -> Gsm {
    let about: Properties = sim
        .map(|sim| ("sim-id".to_owned(), owned(sim)))
        .into_iter()
        .collect();
    Gsm {
        path: path.to_owned(),
        settings: HashMap::from([("gsm".to_owned(), about)]),
    }
}

fn home() -> (Sim, AccessPoint) {
    let sim = Sim {
        iccid: "1".to_owned(),
        operator: "Lodger".to_owned(),
        ..Sim::default()
    };
    let point = AccessPoint {
        operator: "Home Mobile".to_owned(),
        apn: "internet.home".to_owned(),
        username: "home".to_owned(),
        password: "word".to_owned(),
        ..AccessPoint::default()
    };
    (sim, point)
}

#[test]
fn a_sim_takes_the_connection_made_for_it_before_one_for_any() {
    let saved = [
        gsm("any", None),
        gsm("other", Some("2")),
        gsm("own", Some("1")),
    ];
    let chosen = |iccid| Gsm::for_sim(&saved, iccid).map(|gsm| gsm.path.as_str());
    assert_eq!(chosen(Some("1")), Some("own"));
    assert_eq!(chosen(Some("3")), Some("any"));
    assert_eq!(chosen(None), Some("any"));
    assert_eq!(chosen(Some("")), Some("any"));
    assert_eq!(
        Gsm::for_sim(&saved[1..], Some("3")).map(|gsm| &gsm.path),
        None
    );
}

#[test]
fn only_connections_over_a_modem_are_taken_from_those_saved() {
    let of = |kind: &str| -> Settings {
        HashMap::from([(
            "connection".to_owned(),
            Properties::from([("type".to_owned(), owned(kind))]),
        )])
    };
    let saved = [
        ("wifi".to_owned(), of("802-11-wireless")),
        ("mobile".to_owned(), of("gsm")),
        ("none".to_owned(), Settings::new()),
    ];
    let found: Vec<String> = (Gsm::among(&saved).into_iter())
        .map(|gsm| gsm.path)
        .collect();
    assert_eq!(found, ["mobile"]);
}

#[test]
fn a_connection_comes_up_by_itself_and_roams_unless_it_says_otherwise() {
    let plain = gsm("plain", None);
    assert!(plain.comes_up() && plain.roams());
    let changed = plain.with("connection", "autoconnect", Some(owned(false)));
    let kept = Gsm {
        path: String::new(),
        settings: changed,
    };
    assert!(!kept.comes_up() && kept.roams());
    let changed = kept.with("gsm", "home-only", Some(owned(true)));
    assert_eq!(get::<bool>(&changed["gsm"], "home-only"), Some(true));
    assert_eq!(
        get::<bool>(&changed["connection"], "autoconnect"),
        Some(false)
    );
}

#[test]
fn a_connection_is_kept_to_a_network_until_that_is_taken_out() {
    let plain = gsm("plain", None);
    assert_eq!(plain.network(), None);
    let changed = plain.with("gsm", "network-id", Some(owned("26202")));
    let kept = Gsm {
        path: String::new(),
        settings: changed,
    };
    assert_eq!(kept.network().as_deref(), Some("26202"));
    let changed = kept.with("gsm", "network-id", None);
    assert!(!changed["gsm"].contains_key("network-id"));
}

#[test]
fn a_connection_made_for_a_sim_is_its_alone_and_stays_at_home() {
    let (sim, point) = home();
    let made = Gsm {
        path: String::new(),
        settings: Gsm::settings_for(&sim, &point, "Mobile Data"),
    };
    assert!(made.comes_up() && !made.roams());
    assert_eq!(made.sim().as_deref(), Some("1"));
    let text = |group: &str, key: &str| get::<String>(&made.settings[group], key);
    assert_eq!(text("connection", "id").as_deref(), Some("Home Mobile"));
    assert_eq!(text("connection", "type").as_deref(), Some("gsm"));
    assert_eq!(made.apn(), "internet.home");
    assert_eq!(made.username(), "home");
    assert_eq!(text("gsm", "password").as_deref(), Some("word"));
    assert_eq!(text("connection", "uuid").map(|uuid| uuid.len()), Some(36));
    let unnamed = Gsm::settings_for(&Sim::default(), &AccessPoint::default(), "Mobile Data");
    assert_eq!(
        get::<String>(&unnamed["connection"], "id").as_deref(),
        Some("Mobile Data")
    );
}

#[test]
fn a_connection_moved_to_an_access_point_without_a_password_has_none() {
    let (sim, point) = home();
    let made = Gsm {
        path: String::new(),
        settings: Gsm::settings_for(&sim, &point, ""),
    };
    let plain = AccessPoint {
        apn: "web".to_owned(),
        ..AccessPoint::default()
    };
    let moved = Gsm {
        path: String::new(),
        settings: made.moved_to(&plain),
    };
    assert_eq!(moved.apn(), "web");
    assert_eq!(moved.username(), "");
    assert!(!moved.settings["gsm"].contains_key("password"));
    assert_eq!(moved.sim().as_deref(), Some("1"));
    assert!(!moved.roams());
    assert_ne!(
        moved.settings["connection"]["uuid"],
        made.settings["connection"]["uuid"]
    );
}

#[test]
fn settings_for_omits_sim_id_when_iccid_is_empty() {
    let (_, point) = home();
    let settings = Gsm::settings_for(&Sim::default(), &point, "Mobile Data");
    assert!(
        !settings["gsm"].contains_key("sim-id"),
        "empty sim-id must be omitted from gsm settings"
    );
}

#[test]
fn moved_to_strips_stale_password_flags() {
    let (sim, point) = home();
    let mut settings = Gsm::settings_for(&sim, &point, "");
    settings
        .get_mut("gsm")
        .expect("gsm section")
        .insert("password-flags".to_owned(), owned(1_u32));
    let original = Gsm {
        path: String::new(),
        settings,
    };

    let plain = AccessPoint {
        apn: "web".to_owned(),
        ..AccessPoint::default()
    };
    let moved_plain = original.moved_to(&plain);
    assert!(!moved_plain["gsm"].contains_key("password-flags"));
    assert!(!moved_plain["gsm"].contains_key("password"));

    let moved_secret = original.moved_to(&point);
    assert!(!moved_secret["gsm"].contains_key("password-flags"));
    assert_eq!(
        get::<String>(&moved_secret["gsm"], "password").as_deref(),
        Some("word")
    );
}
