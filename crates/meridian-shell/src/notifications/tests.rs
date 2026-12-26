use super::*;

fn from(id: u32, app: &str) -> Notification {
    Notification {
        id,
        owner: None,
        poster: None,
        app: app.to_owned(),
        entry: String::new(),
        settings: String::new(),
        summary: String::new(),
        body: String::new(),
        icon: String::new(),
        png: None,
        actions: Vec::new(),
        default_action: String::new(),
        critical: false,
        low: false,
        transient: false,
        resident: false,
        timeout: -1,
        reply_placeholder: String::new(),
        time: 0,
        picture: None,
    }
}

#[test]
fn a_sandboxed_app_goes_by_its_own_entry_and_changes_only_its_own() {
    let app = Poster::App(Some("org.example.App".to_owned()));
    assert_eq!(
        app.entry("org.hexmoss.meridian.Settings".to_owned(), "Settings"),
        "org.example.App"
    );
    assert_eq!(
        app.entry("org.example.App.Tool.desktop".to_owned(), ""),
        "org.example.App.Tool.desktop"
    );
    assert_eq!(
        app.entry("org.example.Apple".to_owned(), ""),
        "org.example.App"
    );
    assert_eq!(app.entry(String::new(), "Settings"), "org.example.App");
    let unnamed = Poster::App(None);
    assert_eq!(
        unnamed.entry("org.hexmoss.meridian.Settings".to_owned(), "Settings"),
        ""
    );
    assert!(app.may_change(&app) && Poster::Session.may_change(&Poster::Session));
    assert!(!app.may_change(&Poster::Session) && !Poster::Session.may_change(&app));
    assert!(!unnamed.may_change(&unnamed));
    assert_eq!(unnamed.settings("", "org.hexmoss.meridian.Settings"), "");
    assert_eq!(
        app.settings("org.example.App", "Settings"),
        "org-example-app"
    );
}

#[test]
fn an_image_sent_with_padded_rows_is_kept_as_its_pixels() {
    // Two pixels a row, red then blue, rows padded to eight bytes.
    let pixels: Vec<u8> = [[255, 0, 0, 0, 0, 255, 9, 9]; 2].concat();
    let image = (2_i32, 2_i32, 8_i32, false, 8_i32, 3_i32, pixels);
    let png = png_of(image).expect("an image");
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("a PNG");
    let mut decoded = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut decoded).expect("a frame");
    assert_eq!((info.width, info.height), (2, 2));
    assert_eq!(
        &decoded[..info.buffer_size()],
        [[255, 0, 0, 0, 0, 255]; 2].concat()
    );
    let short = (2_i32, 2_i32, 8_i32, false, 8_i32, 3_i32, vec![0_u8; 10]);
    assert!(png_of(short).is_none(), "a short image is refused");
}

#[test]
fn a_large_image_is_kept_shrunk_its_colour_weighed_by_alpha() {
    // Opaque red beside clear green, every pixel, 1000 by 600.
    let row: Vec<u8> = [[255, 0, 0, 255], [0, 255, 0, 0]].concat().repeat(500);
    let image = (
        1000_i32,
        600_i32,
        4000_i32,
        true,
        8_i32,
        4_i32,
        row.repeat(600),
    );
    let png = png_of(image).expect("an image");
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("a PNG");
    let mut decoded = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut decoded).expect("a frame");
    assert_eq!((info.width, info.height), (250, 150));
    assert_eq!(&decoded[..4], [255, 0, 0, 128]);
}

#[test]
fn an_app_s_notifications_go_together_newest_first() {
    let passing = Notification {
        transient: true,
        ..from(5, "Mail")
    };
    let groups = by_app(&[
        from(1, "Chat"),
        from(2, "Mail"),
        from(3, "Chat"),
        from(4, "Chat"),
        passing,
    ]);
    let ids: Vec<(&str, Vec<u32>)> = groups
        .iter()
        .map(|(app, group)| {
            (
                app.as_str(),
                group.iter().map(|notification| notification.id).collect(),
            )
        })
        .collect();
    assert_eq!(ids, [("Chat", vec![4, 3, 1]), ("Mail", vec![2])]);
}

#[test]
fn the_plain_text_tells_where_its_links_are() {
    let (markup, _) =
        markup_of("<b>Tom &amp; Ann</b> read https://example.org/a?b=1&amp;c=2 &#x2014; ok");
    let (text, links) = plain(&markup);
    assert_eq!(
        text,
        "Tom & Ann read https://example.org/a?b=1&c=2 \u{2014} ok"
    );
    assert_eq!(
        links,
        [(15..44, "https://example.org/a?b=1&c=2".to_owned())]
    );
    assert_eq!(&text[links[0].0.clone()], links[0].1);
    assert_eq!(plain("a & b <i").0, "a & b ");
}

#[test]
fn text_that_is_not_markup_shows_as_it_is() {
    assert_eq!(markup_of("a < b & c").0, "a &lt; b &amp; c");
    assert_eq!(markup_of("<foo>x</foo>").0, "&lt;foo&gt;x&lt;/foo&gt;");
    assert_eq!(markup_of("<b>x</i>").0, "&lt;b&gt;x&lt;/i&gt;");
    assert_eq!(
        markup_of("<span weight='bold'>x</span> &#169;").0,
        "<span weight='bold'>x</span> &#169;"
    );
}

#[test]
fn web_addresses_in_the_text_are_links() {
    assert_eq!(
        markup_of("See https://example.com/a?b=1&c=2."),
        (
            "See <a href=\"https://example.com/a?b=1&amp;c=2\">https://example.com/a?b=1&amp;c=2</a>."
                .to_owned(),
            vec!["https://example.com/a?b=1&c=2".to_owned()]
        )
    );
    assert_eq!(
        markup_of("(about https://en.wikipedia.org/wiki/Rust_(language))").1,
        ["https://en.wikipedia.org/wiki/Rust_(language)"]
    );
    assert_eq!(
        markup_of("<https://example.org> and https://example.org").1,
        ["https://example.org"]
    );
}

#[test]
fn long_runs_of_brackets_or_schemes_are_read_through_once() {
    let brackets = format!("https://a{}", ")".repeat(200_000));
    let schemes = "http:// ".repeat(100_000);
    for text in [brackets, schemes] {
        let started = std::time::Instant::now();
        linked(&text);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "{:?} to link {} bytes",
            started.elapsed(),
            text.len()
        );
    }
    assert_eq!(linked("https://a)))").1, ["https://a"]);
}

#[test]
fn a_notification_keeps_a_few_actions_besides_a_click_and_an_answer() {
    let mut actions = vec!["x".repeat(2048), "Too long a key".to_owned()];
    actions.extend(
        (0..100_000).flat_map(|number| [format!("action-{number}"), format!("Action {number}")]),
    );
    actions[3] = "é".repeat(5 * 1024);
    for key in ["default", INLINE_REPLY, "default"] {
        actions.extend([key.to_owned(), "Open".to_owned()]);
    }
    let kept = actions_of(actions);
    let keys: Vec<&str> = kept.iter().map(|(key, _)| key.as_str()).collect();
    let others: Vec<String> = (0..MAX_ACTIONS)
        .map(|number| format!("action-{number}"))
        .collect();
    assert_eq!(keys[..MAX_ACTIONS], others);
    assert_eq!(keys[MAX_ACTIONS..], ["default", INLINE_REPLY]);
    assert_eq!(kept[0].1, "é".repeat(MAX_SUMMARY_BYTES / 2));
}

#[test]
fn a_summary_or_body_too_long_is_cut_between_characters() {
    let long = format!("a{}", "é".repeat(600));
    let kept = cut(long.clone(), MAX_SUMMARY_BYTES);
    assert_eq!(kept.len(), MAX_SUMMARY_BYTES - 1);
    assert!(long.starts_with(&kept));
    assert_eq!(cut("short".to_owned(), MAX_SUMMARY_BYTES), "short");
}

#[test]
fn links_in_markup_are_kept_only_to_the_web_and_mail() {
    assert_eq!(
        markup_of("<b>Hi</b> <a href=\"https://example.org\">there</a>"),
        (
            "<b>Hi</b> <a href=\"https://example.org\">there</a>".to_owned(),
            vec!["https://example.org".to_owned()]
        )
    );
    assert_eq!(
        markup_of("<a href=\"file:///etc/passwd\">this</a> or <a href='mailto:a@b.org'>me</a>"),
        (
            "this or <a href='mailto:a@b.org'>me</a>".to_owned(),
            vec!["mailto:a@b.org".to_owned()]
        )
    );
}

#[test]
fn text_that_is_not_markup_is_shown_as_it_is() {
    assert_eq!(
        markup_of("1 < 2 at http://example.org").0,
        "1 &lt; 2 at <a href=\"http://example.org\">http://example.org</a>"
    );
}

#[test]
fn links_to_one_place_have_one_button() {
    let links = [
        "https://www.example.org/a",
        "https://example.org/b",
        "mailto:me@example.org",
        "https://example.com",
    ]
    .map(str::to_owned);
    assert_eq!(
        places_of(&links),
        [
            (
                "https://www.example.org/a".to_owned(),
                "example.org".to_owned()
            ),
            (
                "mailto:me@example.org".to_owned(),
                "me@example.org".to_owned()
            ),
        ]
    );
}

#[test]
fn a_code_is_found_where_one_is_spoken_of() {
    assert_eq!(
        code_of("Sign in", "Your verification code is 482913."),
        Some("482913".to_owned())
    );
    assert_eq!(
        code_of("G-482913 is your Google code", ""),
        Some("482913".to_owned())
    );
    assert_eq!(
        code_of("Code", "Enter 123 456 to log in"),
        Some("123456".to_owned())
    );
    assert_eq!(code_of("Code", "Enter 123 4567 to log in"), None);
    assert_eq!(
        code_of("PIN", "<b>1234</b> is your PIN"),
        Some("1234".to_owned())
    );
    assert_eq!(code_of("Meeting", "Room 4021 at 10:30"), None);
    assert_eq!(
        code_of("Your code", "See https://example.org/12345678 for 5531"),
        Some("5531".to_owned())
    );
}

#[test]
fn kept_notifications_round_trip_through_zvariant() {
    let kept: Vec<Kept> = vec![(
        7,
        "Mail".to_owned(),
        "org.example.Mail".to_owned(),
        "New message".to_owned(),
        "Hello & <world>".to_owned(),
        "mail-unread".to_owned(),
        vec![1, 2, 3, 4],
        1_700_000_000_000_000,
        true,
    )];
    let encoded = encode_kept(&kept);
    assert_eq!(decode_kept(&encoded), Some(kept));
    assert_eq!(decode_kept(b""), None);
}

#[test]
fn sandboxed_notification_icons_are_restricted_to_shared_folders() {
    let host = Poster::Session;
    assert_eq!(
        host.icon("/etc/hostname".to_owned()),
        IconChoice::Direct("/etc/hostname".to_owned())
    );

    let app_id = format!("org.example.NotifyTest{}", std::process::id());
    let boxed = Poster::App(Some(app_id.clone()));
    assert_eq!(
        boxed.icon("mail-unread-symbolic".to_owned()),
        IconChoice::Direct("mail-unread-symbolic".to_owned())
    );
    assert_eq!(
        boxed.icon("/etc/hostname".to_owned()),
        IconChoice::Shared {
            app: app_id.clone(),
            path: PathBuf::from("/etc/hostname"),
        }
    );
    assert_eq!(
        boxed.icon("file:///etc/hostname".to_owned()),
        IconChoice::Shared {
            app: app_id.clone(),
            path: PathBuf::from("/etc/hostname"),
        }
    );
    assert_eq!(
        Poster::App(None).icon("/etc/hostname".to_owned()),
        IconChoice::Dropped
    );
    assert!(stage_shared_icon(&app_id, Path::new("/etc/hostname"), 1, 1).is_none());

    if let Some(runtime) = meridian_dirs::runtime_dir() {
        let shared = runtime.join("app").join(&app_id);
        std::fs::create_dir_all(&shared).expect("shared app dir");
        let ok_file = shared.join("avatar.png");
        std::fs::write(&ok_file, b"png").expect("shared file");
        let escape_link = shared.join("escape.png");
        let _ = std::fs::remove_file(&escape_link);
        std::os::unix::fs::symlink("/etc/hostname", &escape_link).expect("symlink");

        let staged = stage_shared_icon(&app_id, &ok_file, 99, 12345)
            .expect("shared file stages into private runtime dir");
        assert_ne!(staged, ok_file);
        assert_eq!(std::fs::read(&staged).expect("staged bytes"), b"png");
        let _ = std::fs::remove_file(&staged);
        assert!(stage_shared_icon(&app_id, &escape_link, 99, 12346).is_none());

        let _ = std::fs::remove_dir_all(&shared);
    }
}

#[test]
fn write_picture_creates_private_nested_directories_and_files() {
    use std::os::unix::fs::MetadataExt;

    let root = tempfile::tempdir().expect("tempdir");
    let dir = root.path().join("meridian").join("notifications");
    let path = write_picture_in(&dir, 7, 42, b"png-bytes").expect("picture written");
    assert_eq!(path, dir.join("7-42.png"));
    assert_eq!(fs::read(&path).expect("bytes"), b"png-bytes");
    assert_eq!(
        fs::metadata(root.path().join("meridian"))
            .expect("parent metadata")
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&dir).expect("dir metadata").mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&path).expect("file metadata").mode() & 0o777,
        0o600
    );
}

#[test]
fn png_of_rejects_overflowing_dimensions() {
    assert!(png_of((i32::MAX, i32::MAX, i32::MAX, true, 8, 4, Vec::new())).is_none());
    assert!(png_of((0, 1, 4, true, 8, 4, Vec::new())).is_none());
    assert!(png_of((1, 0, 4, true, 8, 4, Vec::new())).is_none());
}

#[test]
fn take_matching_ids_preserves_unlisted_notifications() {
    let mut notifications = vec![from(1, "Mail"), from(2, "Chat"), from(3, "Mail")];
    let gone = take_matching_ids(&mut notifications, &[1, 2]);
    let gone_ids: Vec<u32> = gone.iter().map(|n| n.id).collect();
    let kept_ids: Vec<u32> = notifications.iter().map(|n| n.id).collect();
    assert_eq!(gone_ids, vec![1, 2]);
    assert_eq!(kept_ids, vec![3]);
}

#[test]
fn departed_poster_body_click_falls_back_to_entry_activation() {
    let mut notifications = vec![
        Notification {
            poster: Some(":1.42".to_owned()),
            entry: "org.example.Updates".to_owned(),
            actions: vec![
                ("default".to_owned(), String::new()),
                (
                    "btn:0:app.show-updates".to_owned(),
                    "Open Updates".to_owned(),
                ),
            ],
            ..from(1, "Updates")
        },
        Notification {
            poster: Some(":1.99".to_owned()),
            entry: "org.example.Chat".to_owned(),
            actions: vec![("default".to_owned(), String::new())],
            ..from(2, "Chat")
        },
    ];

    assert_eq!(
        resolve_activation(&notifications[0], "default"),
        Activation::Poster
    );

    clear_poster(&mut notifications, ":1.42");

    assert_eq!(
        resolve_activation(&notifications[0], "default"),
        Activation::Fallback(Some(Activated::Entry("org.example.Updates".to_owned())))
    );
    assert_eq!(
        resolve_activation(&notifications[1], "default"),
        Activation::Poster
    );

    let unnamed = Notification {
        poster: None,
        actions: vec![("default".to_owned(), String::new())],
        ..from(3, "Mail")
    };
    assert_eq!(
        resolve_activation(&unnamed, "default"),
        Activation::Fallback(Some(Activated::App("Mail".to_owned())))
    );

    let with_default_action = Notification {
        poster: None,
        entry: "org.hexmoss.Agora".to_owned(),
        actions: vec![("default".to_owned(), String::new())],
        default_action: "app.show-updates".to_owned(),
        ..from(4, "Software")
    };
    assert_eq!(
        resolve_activation(&with_default_action, "default"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.hexmoss.Agora".to_owned(),
            action: "show-updates".to_owned(),
        }))
    );

    let bare_default_action = Notification {
        default_action: "show-updates".to_owned(),
        ..with_default_action
    };
    assert_eq!(
        resolve_activation(&bare_default_action, "default"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.hexmoss.Agora".to_owned(),
            action: "show-updates".to_owned(),
        }))
    );
}

#[test]
fn departed_poster_button_click_falls_back_to_entry_action_or_entry() {
    let mut notification = Notification {
        poster: Some(":1.42".to_owned()),
        entry: "org.example.Updates".to_owned(),
        actions: vec![
            ("default".to_owned(), String::new()),
            (
                "btn:0:app.show-updates".to_owned(),
                "Open Updates".to_owned(),
            ),
            ("btn:1:show-updates".to_owned(), "Show Updates".to_owned()),
            ("app.open-settings".to_owned(), "Settings".to_owned()),
            ("refresh".to_owned(), "Refresh".to_owned()),
            ("btn:2:".to_owned(), "Open".to_owned()),
        ],
        ..from(1, "Updates")
    };

    assert_eq!(
        resolve_activation(&notification, "btn:0:app.show-updates"),
        Activation::Poster
    );

    clear_poster(std::slice::from_mut(&mut notification), ":1.42");

    assert_eq!(
        resolve_activation(&notification, "btn:0:app.show-updates"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.example.Updates".to_owned(),
            action: "show-updates".to_owned(),
        }))
    );
    assert_eq!(
        resolve_activation(&notification, "btn:1:show-updates"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.example.Updates".to_owned(),
            action: "show-updates".to_owned(),
        }))
    );
    assert_eq!(
        resolve_activation(&notification, "app.open-settings"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.example.Updates".to_owned(),
            action: "open-settings".to_owned(),
        }))
    );
    assert_eq!(
        resolve_activation(&notification, "refresh"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.example.Updates".to_owned(),
            action: "refresh".to_owned(),
        }))
    );
    assert_eq!(
        resolve_activation(&notification, "btn:2:"),
        Activation::Fallback(Some(Activated::Entry("org.example.Updates".to_owned())))
    );
    assert_eq!(
        resolve_activation(&notification, "btn:2:app."),
        Activation::Fallback(Some(Activated::Entry("org.example.Updates".to_owned())))
    );
    assert_eq!(
        resolve_activation(&notification, "btn:2:default"),
        Activation::Fallback(Some(Activated::Entry("org.example.Updates".to_owned())))
    );
    assert_eq!(
        resolve_activation(&notification, "btn:abc:custom"),
        Activation::Fallback(Some(Activated::EntryAction {
            entry: "org.example.Updates".to_owned(),
            action: "btn:abc:custom".to_owned(),
        }))
    );

    let without_entry = Notification {
        poster: None,
        actions: vec![("btn:0:app.show-updates".to_owned(), "Open".to_owned())],
        ..from(2, "Unknown")
    };
    assert_eq!(
        resolve_activation(&without_entry, "btn:0:app.show-updates"),
        Activation::Fallback(None)
    );

    let live_without_default = Notification {
        poster: Some(":1.50".to_owned()),
        entry: "org.example.Updates".to_owned(),
        ..from(3, "Updates")
    };
    assert_eq!(
        resolve_activation(&live_without_default, "default"),
        Activation::Fallback(Some(Activated::Entry("org.example.Updates".to_owned())))
    );

    let bare = Notification {
        poster: None,
        actions: vec![("default".to_owned(), String::new())],
        ..from(4, "")
    };
    assert_eq!(
        resolve_activation(&bare, "default"),
        Activation::Fallback(None)
    );
}

#[test]
fn bare_url_followed_by_angle_bracket_preserves_text_and_clean_link() {
    let (markup, links) = markup_of("See http://example.com>details");
    assert_eq!(links, vec!["http://example.com"]);
    let (body, body_links) = plain(&markup);
    assert_eq!(body, "See http://example.com>details");
    assert_eq!(body_links, vec![(4..22, "http://example.com".to_owned())]);

    let (empty_text, empty_links) = plain("<a href=\"\">click</a>");
    assert_eq!(empty_text, "click");
    assert_eq!(empty_links, Vec::new());
}

#[test]
fn non_critical_banner_timeout_is_clamped_to_ceiling() {
    let mut notification = from(10, "Chat");
    notification.timeout = i32::MAX;
    notification.critical = false;
    let notice = Notice::of(&notification);
    assert_eq!(notice.stays, Stay::For(Duration::from_secs(60)));

    notification.critical = true;
    assert_eq!(Notice::of(&notification).stays, Stay::UntilDismissed);
}

#[test]
fn low_urgency_flood_from_one_sender_does_not_evict_other_apps_critical_alert() {
    let victim = Poster::App(Some("org.example.Alarm".to_owned()));
    let flooder = Poster::App(Some("org.example.Spam".to_owned()));
    let mut list = vec![Notification {
        owner: Some(victim),
        critical: true,
        ..from(1, "Alarm")
    }];
    for id in 2..=105_u32 {
        list.push(Notification {
            owner: Some(flooder.clone()),
            low: true,
            ..from(id, "Spam")
        });
    }
    let evicted = eviction_ids(&list, Some(&flooder), MAX_KEPT);
    assert_eq!(evicted.len(), 5);
    assert!(
        !evicted.contains(&1),
        "critical alert from another app must not be evicted by low-urgency flood: {evicted:?}"
    );
}
