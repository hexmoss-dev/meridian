use super::*;

fn test_state() -> State {
    let spec = TraySpec::new("org.example.Tray", "Example")
        .category(TrayCategory::Communications)
        .status(TrayStatus::NeedsAttention)
        .icon_name("mail-unread-symbolic")
        .attention_icon_name("mail-mark-important-symbolic")
        .tooltip(TrayToolTip::new("Example").description("2 unread"))
        .menu([
            TrayMenuItem::item("show", "Show_Window"),
            TrayMenuItem::check("mute", "Mute", true),
            TrayMenuItem::separator(),
            TrayMenuItem::submenu("Status", [TrayMenuItem::radio("away", "Away", false)]),
            TrayMenuItem::item("quit", "Quit"),
        ]);
    let (events_tx, events_rx) = async_channel::bounded(MAX_QUEUED_EVENTS);
    let mut ids = IdPool::new();
    let menu = CompiledMenu::compile(1, &spec.menu, &mut ids);
    State {
        spec,
        ids,
        menu,
        outbox: None,
        activation_token: None,
        events_tx,
        events_rx,
    }
}

#[test]
fn tray_pixmap_converts_rgba_to_network_argb32() {
    let pix = TrayPixmap::from_rgba(2, 1, &[0x11, 0x22, 0x33, 0xFF, 0x44, 0x55, 0x66, 0x80])
        .expect("valid rgba");
    assert_eq!((pix.width, pix.height), (2, 1));
    assert_eq!(
        pix.argb32,
        vec![0xFF, 0x11, 0x22, 0x33, 0x80, 0x44, 0x55, 0x66]
    );
    assert!(TrayPixmap::from_rgba(2, 2, &[0; 4]).is_none());
}

#[test]
fn dbusmenu_encodes_items_checks_submenus_separators_and_escapes_underscores() {
    let state = test_state();
    let (rev, (root_id, _, children)) = state.menu.layout_of(0, -1, &[]);
    assert_eq!(rev, 1);
    assert_eq!(root_id, 0);
    assert_eq!(children.len(), 5);

    let decode = |v: &OwnedValue| -> (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) {
        v.try_clone().unwrap().try_into().unwrap()
    };
    let (show_id, show_props, _) = decode(&children[0]);
    assert_eq!(
        String::try_from(show_props["label"].try_clone().unwrap()).unwrap(),
        "Show__Window"
    );
    assert_eq!(
        state.menu.actions.get(&show_id).map(String::as_str),
        Some("show")
    );

    let (_, mute_props, _) = decode(&children[1]);
    assert_eq!(
        String::try_from(mute_props["toggle-type"].try_clone().unwrap()).unwrap(),
        "checkmark"
    );
    assert_eq!(
        i32::try_from(mute_props["toggle-state"].try_clone().unwrap()).unwrap(),
        1
    );

    let (_, sep_props, _) = decode(&children[2]);
    assert_eq!(
        String::try_from(sep_props["type"].try_clone().unwrap()).unwrap(),
        "separator"
    );

    let (_, sub_props, sub_children) = decode(&children[3]);
    assert_eq!(
        String::try_from(sub_props["children-display"].try_clone().unwrap()).unwrap(),
        "submenu"
    );
    assert_eq!(sub_children.len(), 1);
    let (away_id, away_props, _) = decode(&sub_children[0]);
    assert_eq!(
        String::try_from(away_props["toggle-type"].try_clone().unwrap()).unwrap(),
        "radio"
    );
    assert_eq!(
        i32::try_from(away_props["toggle-state"].try_clone().unwrap()).unwrap(),
        0
    );
    assert_eq!(
        state.menu.actions.get(&away_id).map(String::as_str),
        Some("away")
    );
}

#[test]
fn sni_and_dbusmenu_calls_forward_activation_tokens_and_events() {
    fn make_call<T: serde::Serialize + zbus::zvariant::DynamicType>(
        path: &str,
        iface: &str,
        member: &str,
        body: &T,
    ) -> zbus::Message {
        zbus::Message::method_call(path, member)
            .unwrap()
            .interface(iface)
            .unwrap()
            .build(body)
            .unwrap()
    }

    let mut state = test_state();

    // Token stashed before Activate is delivered once and cleared.
    let tok = make_call(
        ITEM_PATH,
        ITEM_IFACE,
        "ProvideXdgActivationToken",
        &("tok-123",),
    );
    dispatch_call(&tok, &mut state).unwrap();
    let act = make_call(ITEM_PATH, ITEM_IFACE, "Activate", &(0_i32, 0_i32));
    dispatch_call(&act, &mut state).unwrap();
    assert_eq!(
        state.events_rx.try_recv().unwrap(),
        TrayEvent::Activate {
            activation_token: Some("tok-123".to_owned())
        }
    );

    // Next call without a new token delivers None.
    let sec = make_call(ITEM_PATH, ITEM_IFACE, "SecondaryActivate", &(0_i32, 0_i32));
    dispatch_call(&sec, &mut state).unwrap();
    assert_eq!(
        state.events_rx.try_recv().unwrap(),
        TrayEvent::SecondaryActivate {
            activation_token: None
        }
    );

    // Scroll event.
    let scroll = make_call(ITEM_PATH, ITEM_IFACE, "Scroll", &(120_i32, "vertical"));
    dispatch_call(&scroll, &mut state).unwrap();
    assert_eq!(
        state.events_rx.try_recv().unwrap(),
        TrayEvent::Scroll {
            delta: 120,
            orientation: "vertical".to_owned()
        }
    );

    // Menu click resolves numeric id back to string key and consumes token.
    let quit_id = state
        .menu
        .actions
        .iter()
        .find_map(|(&num, key)| (key == "quit").then_some(num))
        .expect("quit id");
    let tok2 = make_call(
        ITEM_PATH,
        ITEM_IFACE,
        "ProvideXdgActivationToken",
        &("tok-menu",),
    );
    dispatch_call(&tok2, &mut state).unwrap();
    let click = make_call(
        MENU_PATH,
        MENU_IFACE,
        "Event",
        &(quit_id, "clicked", Value::from(0_i32), 0_u32),
    );
    dispatch_call(&click, &mut state).unwrap();
    assert_eq!(
        state.events_rx.try_recv().unwrap(),
        TrayEvent::MenuItem {
            id: "quit".to_owned(),
            activation_token: Some("tok-menu".to_owned())
        }
    );
}

#[test]
fn item_properties_expose_menu_path_only_when_menu_non_empty() {
    let mut spec = TraySpec::new("org.example.Empty", "Empty");
    let empty_menu = item_property(&spec, "Menu").unwrap();
    assert_eq!(OwnedObjectPath::try_from(empty_menu).unwrap().as_str(), "/");
    spec = spec.menu([TrayMenuItem::item("quit", "Quit")]);
    let filled_menu = item_property(&spec, "Menu").unwrap();
    assert_eq!(
        OwnedObjectPath::try_from(filled_menu).unwrap().as_str(),
        MENU_PATH
    );
}

#[test]
fn disabled_or_hidden_items_do_not_fire_and_ids_stay_stable_across_updates() {
    let mut ids = IdPool::new();
    let initial = [
        TrayMenuItem::item("mute", "Mute"),
        TrayMenuItem::item("disabled", "Disabled").enabled(false),
        TrayMenuItem::item("hidden", "Hidden").visible(false),
        TrayMenuItem::submenu("Sub", [TrayMenuItem::item("nested", "Nested")]).enabled(false),
        TrayMenuItem::item("quit", "Quit"),
    ];
    let first = CompiledMenu::compile(1, &initial, &mut ids);
    let mute_id = *ids.action_ids.get("mute").expect("mute id");
    let disabled_id = *ids.action_ids.get("disabled").expect("disabled id");
    let hidden_id = *ids.action_ids.get("hidden").expect("hidden id");
    let nested_id = *ids.action_ids.get("nested").expect("nested id");
    let quit_id = *ids.action_ids.get("quit").expect("quit id");
    assert_eq!(
        first.actions.get(&mute_id).map(String::as_str),
        Some("mute")
    );
    assert!(!first.actions.contains_key(&disabled_id));
    assert!(!first.actions.contains_key(&hidden_id));
    assert!(!first.actions.contains_key(&nested_id));
    assert_eq!(
        first.actions.get(&quit_id).map(String::as_str),
        Some("quit")
    );

    // Recompiling after prepending a new item and removing "mute" preserves
    // "quit"'s numeric ID and never reuses "mute"'s old ID for another action.
    let updated = [
        TrayMenuItem::item("new_top", "New Top"),
        TrayMenuItem::item("quit", "Quit"),
    ];
    let second = CompiledMenu::compile(2, &updated, &mut ids);
    assert_eq!(
        second.actions.get(&quit_id).map(String::as_str),
        Some("quit")
    );
    assert!(!second.actions.contains_key(&mute_id));
}

#[test]
fn root_introspection_and_property_interface_validation() {
    let mut state = test_state();
    let introspect = zbus::Message::method_call("/", "Introspect")
        .unwrap()
        .interface(bus::INTROSPECTABLE)
        .unwrap()
        .build(&())
        .unwrap();
    assert!(dispatch_call(&introspect, &mut state).is_ok());

    let ping = zbus::Message::method_call("/", "Ping")
        .unwrap()
        .interface(bus::PEER)
        .unwrap()
        .build(&())
        .unwrap();
    assert!(dispatch_call(&ping, &mut state).is_ok());

    let wrong_iface = zbus::Message::method_call(ITEM_PATH, "Get")
        .unwrap()
        .interface(bus::PROPERTIES)
        .unwrap()
        .build(&("org.example.Wrong", "Title"))
        .unwrap();
    assert_eq!(
        dispatch_call(&wrong_iface, &mut state)
            .err()
            .map(|(e, _)| e),
        Some(bus::error::UNKNOWN_INTERFACE)
    );

    let wrong_all = zbus::Message::method_call(MENU_PATH, "GetAll")
        .unwrap()
        .interface(bus::PROPERTIES)
        .unwrap()
        .build(&("org.example.Wrong",))
        .unwrap();
    assert_eq!(
        dispatch_call(&wrong_all, &mut state).err().map(|(e, _)| e),
        Some(bus::error::UNKNOWN_INTERFACE)
    );
}
