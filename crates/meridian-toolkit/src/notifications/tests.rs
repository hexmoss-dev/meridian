use super::*;

#[test]
fn priority_maps_to_portal_strings_and_fdo_urgency() {
    assert_eq!(Priority::Low.portal_name(), "low");
    assert_eq!(Priority::Normal.portal_name(), "normal");
    assert_eq!(Priority::High.portal_name(), "high");
    assert_eq!(Priority::Urgent.portal_name(), "urgent");
    assert_eq!(Priority::Low.fdo_urgency(), 0);
    assert_eq!(Priority::Normal.fdo_urgency(), 1);
    assert_eq!(Priority::High.fdo_urgency(), 1);
    assert_eq!(Priority::Urgent.fdo_urgency(), 2);
}

#[test]
fn portal_payload_includes_all_configured_fields() {
    let notice = Notification::new("msg-1", "Ada")
        .body("Hello <world>")
        .icon("mail-unread-symbolic")
        .priority(Priority::High)
        .category("im.received")
        .default_action_with_target("open-chat", "room-42")
        .button_with_target("Reply", "reply", "room-42");
    let payload = portal_payload(&notice);
    assert_eq!(payload.get("title"), Some(&Variant::from("Ada")));
    assert_eq!(payload.get("body"), Some(&Variant::from("Hello <world>")));
    assert_eq!(payload.get("priority"), Some(&Variant::from("high")));
    assert_eq!(payload.get("category"), Some(&Variant::from("im.received")));
    assert_eq!(
        payload.get("default-action"),
        Some(&Variant::from("open-chat"))
    );
    assert_eq!(
        payload.get("default-action-target"),
        Some(&Variant::from("room-42"))
    );
    assert!(payload.contains_key("icon"));
    assert!(payload.contains_key("buttons"));
}

#[test]
fn fdo_actions_and_hints_encode_default_and_buttons() {
    let notice = Notification::new("msg-2", "Title")
        .priority(Priority::Urgent)
        .category("call.incoming")
        .default_action_with_target("focus", "call-1")
        .button("Answer", "answer")
        .button_with_target("Decline", "decline", "call-1");
    let (actions, map) = fdo_actions(&notice);
    assert_eq!(actions[0], "default");
    assert_eq!(actions[1], "");
    assert_eq!(actions[3], "Answer");
    assert_eq!(actions[5], "Decline");
    assert_eq!(map.get(&actions[2]), Some(&("answer".to_owned(), None)));
    assert_eq!(
        map.get(&actions[4]),
        Some(&("decline".to_owned(), Some("call-1".to_owned())))
    );
    let hints = fdo_hints("org.example.Chat", &notice);
    assert_eq!(hints.get("urgency"), Some(&Variant::U8(2)));
    assert_eq!(
        hints.get("desktop-entry"),
        Some(&Variant::from("org.example.Chat"))
    );
    assert_eq!(hints.get("category"), Some(&Variant::from("call.incoming")));
    assert_eq!(
        hints.get(DEFAULT_ACTION_HINT),
        Some(&Variant::from("focus"))
    );

    let no_default = Notification::new("msg-2b", "Plain");
    assert!(!fdo_hints("org.example.Chat", &no_default).contains_key(DEFAULT_ACTION_HINT));
}

#[test]
fn fdo_actions_and_hints_encode_inline_reply_and_placeholder() {
    let notice = Notification::new("msg-3", "Ada")
        .default_action_with_target("open", "room-9")
        .inline_reply(
            InlineReply::new("Reply", "reply")
                .target("room-9")
                .placeholder("Write a reply"),
        )
        .button("Mute", "mute");
    let (actions, map) = fdo_actions(&notice);
    assert_eq!(actions[0], "default");
    assert_eq!(actions[1], "");
    assert_eq!(actions[2], INLINE_REPLY_KEY);
    assert_eq!(actions[3], "Reply");
    assert_eq!(actions[5], "Mute");
    assert_eq!(map.get(&actions[4]), Some(&("mute".to_owned(), None)));

    let hints = fdo_hints("org.example.Chat", &notice);
    assert_eq!(
        hints.get(REPLY_PLACEHOLDER_HINT),
        Some(&Variant::from("Write a reply"))
    );

    let empty_placeholder = Notification::new("msg-4", "Ada")
        .inline_reply(InlineReply::new("Reply", "reply").placeholder(""));
    let hints = fdo_hints("org.example.Chat", &empty_placeholder);
    assert!(!hints.contains_key(REPLY_PLACEHOLDER_HINT));
}

#[test]
fn fdo_activation_token_stashes_consumes_once_and_clears_on_close() {
    let mut map = TrackedMap::default();
    map.insert(
        "room-1".to_owned(),
        Tracked {
            server_id: 7,
            default_action: Some(("open".to_owned(), Some("room-1".to_owned()))),
            buttons: HashMap::from([(
                "btn:0:mark".to_owned(),
                ("mark".to_owned(), Some("room-1".to_owned())),
            )]),
            inline_reply: Some(("reply".to_owned(), Some("room-1".to_owned()))),
            activation_token: None,
        },
    );

    map.set_activation_token(7, "xdg-token-1".to_owned());
    let first = resolve_fdo_action(&mut map, 7, "default").unwrap();
    assert_eq!(
        first,
        NotificationAction {
            id: "room-1".to_owned(),
            action: "open".to_owned(),
            target: Some("room-1".to_owned()),
            reply_text: None,
            activation_token: Some("xdg-token-1".to_owned()),
        }
    );

    let second = resolve_fdo_action(&mut map, 7, "btn:0:mark").unwrap();
    assert_eq!(second.activation_token, None);

    map.set_activation_token(7, "xdg-token-2".to_owned());
    map.set_activation_token(7, String::new());
    let cleared = resolve_fdo_action(&mut map, 7, "default").unwrap();
    assert_eq!(cleared.activation_token, None);

    map.set_activation_token(7, "xdg-token-3".to_owned());
    let replied = resolve_fdo_reply(&mut map, 7, "On my way".to_owned()).unwrap();
    assert_eq!(
        replied,
        NotificationAction {
            id: "room-1".to_owned(),
            action: "reply".to_owned(),
            target: Some("room-1".to_owned()),
            reply_text: Some("On my way".to_owned()),
            activation_token: Some("xdg-token-3".to_owned()),
        }
    );

    let fallback = resolve_fdo_action(&mut map, 7, INLINE_REPLY_KEY).unwrap();
    assert_eq!(fallback.action, "reply");
    assert_eq!(fallback.reply_text, None);

    map.set_activation_token(7, "xdg-token-4".to_owned());
    map.remove_server_id(7);
    assert!(resolve_fdo_action(&mut map, 7, "default").is_none());
    assert!(resolve_fdo_reply(&mut map, 7, "late".to_owned()).is_none());
}

#[test]
fn fdo_reply_without_inline_reply_preserves_token_and_reused_server_id_evicts_stale() {
    let mut map = TrackedMap::default();
    map.insert(
        "old-room".to_owned(),
        Tracked {
            server_id: 1,
            default_action: Some(("old-open".to_owned(), None)),
            buttons: HashMap::new(),
            inline_reply: None,
            activation_token: None,
        },
    );
    map.set_activation_token(1, "tok-keep".to_owned());
    assert!(resolve_fdo_reply(&mut map, 1, "spurious".to_owned()).is_none());
    let action = resolve_fdo_action(&mut map, 1, "default").unwrap();
    assert_eq!(action.activation_token.as_deref(), Some("tok-keep"));

    // Daemon restart reuses server_id 1 for a new string id; the stale entry must be evicted.
    map.insert(
        "new-room".to_owned(),
        Tracked {
            server_id: 1,
            default_action: Some(("new-open".to_owned(), None)),
            buttons: HashMap::new(),
            inline_reply: None,
            activation_token: None,
        },
    );
    assert!(map.get("old-room").is_none());
    assert_eq!(map.order.len(), 1);
    map.set_activation_token(1, "tok-new".to_owned());
    let resolved = resolve_fdo_action(&mut map, 1, "default").unwrap();
    assert_eq!(resolved.id, "new-room");
    assert_eq!(resolved.action, "new-open");
    assert_eq!(resolved.activation_token.as_deref(), Some("tok-new"));
}

#[test]
fn portal_payload_falls_back_to_button_for_inline_reply() {
    let notice = Notification::new("msg-portal-reply", "Ada")
        .inline_reply(
            InlineReply::new("Reply", "reply")
                .target("room-42")
                .placeholder("Write a reply"),
        )
        .button("Mute", "mute");
    let payload = portal_payload(&notice);
    let buttons = payload.get("buttons").expect("portal buttons");
    let list: Vec<HashMap<String, zbus::OwnedVariant>> =
        buttons.clone().try_into().expect("buttons array");
    assert_eq!(list.len(), 2);
    assert_eq!(
        String::try_from(list[0].get("label").unwrap().clone()).unwrap(),
        "Reply"
    );
    assert_eq!(
        String::try_from(list[0].get("action").unwrap().clone()).unwrap(),
        "reply"
    );
    assert_eq!(
        String::try_from(list[0].get("target").unwrap().clone()).unwrap(),
        "room-42"
    );
    assert_eq!(
        String::try_from(list[1].get("action").unwrap().clone()).unwrap(),
        "mute"
    );
}

#[test]
fn tracked_map_evicts_oldest_entry_in_fifo_order() {
    let mut map = TrackedMap::default();
    for i in 0..MAX_TRACKED_IDS {
        map.insert(
            format!("id-{i}"),
            Tracked {
                server_id: u32::try_from(i + 1).unwrap(),
                default_action: None,
                buttons: HashMap::new(),
                inline_reply: None,
                activation_token: None,
            },
        );
    }
    // Re-inserting id-0 refreshes it so id-1 becomes the oldest entry.
    map.insert(
        "id-0".to_owned(),
        Tracked {
            server_id: 999,
            default_action: None,
            buttons: HashMap::new(),
            inline_reply: None,
            activation_token: None,
        },
    );
    map.insert(
        "id-new".to_owned(),
        Tracked {
            server_id: 1000,
            default_action: None,
            buttons: HashMap::new(),
            inline_reply: None,
            activation_token: None,
        },
    );
    assert!(map.get("id-0").is_some());
    assert!(map.get("id-1").is_none());
    assert!(map.get("id-new").is_some());
    assert_eq!(map.entries.len(), MAX_TRACKED_IDS);
}
