use meridian_config::groups::{self, AppShortcut, CustomShortcut};
use meridian_loop::bus::error;

use crate::portal::{self, Properties};

use super::{
    AskOutcome, CONFIGURE_COOLDOWN, ConflictSource, Held, MAX_DENIED_APPS, MAX_SESSIONS, Proposed,
    allow_configure, classify_ask_outcome, is_denied_app, propose_shortcuts, question_shortcuts,
    sync::{
        activation_token, apply_kept_descriptions, apply_saved_shortcuts, clear_denied_app,
        record_denied_app, refused_retry_ids, settings_command, sync_held_accelerators,
    },
    triggers::{Asked, accelerator_of, accelerators_match, asked_of},
    validate_create,
};

fn asked(id: &str, description: &str, trigger: &str) -> Asked {
    Asked {
        id: id.to_owned(),
        description: description.to_owned(),
        preferred: accelerator_of(trigger),
    }
}

#[test]
fn revoked_shortcut_is_cleared_and_marked_changed() {
    let mut held = vec![Held {
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Control>m".to_owned(),
        shortcut: None,
    }];
    let changed = sync_held_accelerators("org.example.App", &mut held, &[]);
    assert_eq!(changed, vec!["mute".to_owned()]);
    assert_eq!(held[0].accelerator, "");

    let updated = vec![AppShortcut {
        app_id: "org.example.App".to_owned(),
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Alt>m".to_owned(),
    }];
    let changed = sync_held_accelerators("org.example.App", &mut held, &updated);
    assert_eq!(changed, vec!["mute".to_owned()]);
    assert_eq!(held[0].accelerator, "<Alt>m");
}

#[test]
fn valid_triggers_canonicalize_across_xdg_and_angle_formats() {
    assert_eq!(
        accelerator_of("Ctrl+Shift+C").as_deref(),
        Some("<Shift><Control>c")
    );
    assert_eq!(
        accelerator_of("Ctrl+Shift+V").as_deref(),
        Some("<Shift><Control>v")
    );
    assert_eq!(
        accelerator_of("Ctrl+Shift+Z").as_deref(),
        Some("<Shift><Control>z")
    );
    assert_eq!(
        accelerator_of("Ctrl+Shift+B").as_deref(),
        Some("<Shift><Control>b")
    );
    assert_eq!(
        accelerator_of("CTRL+ALT+m").as_deref(),
        Some("<Control><Alt>m")
    );
    assert_eq!(
        accelerator_of("LOGO+Return").as_deref(),
        Some("<Super>Return")
    );
    assert_eq!(
        accelerator_of("Super+Return").as_deref(),
        Some("<Super>Return")
    );
    assert_eq!(accelerator_of("CTRL+NUM+m").as_deref(), Some("<Control>m"));
    assert_eq!(
        accelerator_of("<Control><Shift>C").as_deref(),
        Some("<Shift><Control>c")
    );
    assert_eq!(
        accelerator_of("  <Primary><Alt>m  ").as_deref(),
        Some("<Control><Alt>m")
    );
    assert_eq!(
        accelerator_of("<Super>Above_Tab").as_deref(),
        Some("<Super>grave")
    );
    assert_eq!(accelerator_of("Print").as_deref(), Some("Print"));
    assert_eq!(
        accelerator_of("XF86AudioMute").as_deref(),
        Some("XF86AudioMute")
    );
    assert_eq!(
        accelerator_of("CTRL+SHIFT+plus").as_deref(),
        Some("<Shift><Control>plus")
    );
}

#[test]
fn empty_and_malformed_triggers_are_ignored_without_panicking() {
    let oversized = format!("CTRL+{}", "a".repeat(300));
    let invalid = [
        "",
        "   ",
        "CTRL+a\0b",
        "<Control>\0m",
        "CTRL+m\n",
        "CTRL+m\t",
        &oversized,
        "CTRL+",
        "+m",
        "CTRL++m",
        "+",
        "CTRL+CTRL+m",
        "CTRL+CONTROL+m",
        "<Control><Control>m",
        "<Control><Primary>m",
        "CTRL+<Alt>m",
        "<Control>+m",
        "<Control>a+b",
        "HYPER+m",
        "META+m",
        "<Hyper>m",
        "<>m",
        "<Controlm",
        "<Control>",
        "CTRL+a b",
        "<Control> m",
        "CTRL+NotAKey",
        "<Control>NoSymbol",
        "Shift_L",
        "CTRL+Control_L",
        "<Super>Super_L",
        "CTRL+VoidSymbol",
    ];
    for trigger in invalid {
        assert_eq!(
            accelerator_of(trigger),
            None,
            "malformed trigger {trigger:?} must be rejected"
        );
    }

    let details = Properties::from([
        ("description".to_owned(), portal::owned("Mute")),
        ("preferred_trigger".to_owned(), portal::owned(42_u32)),
    ]);
    let parsed = asked_of(("mute".to_owned(), details));
    assert_eq!(parsed.id, "mute");
    assert_eq!(parsed.description, "Mute");
    assert_eq!(parsed.preferred, None);
}

#[test]
fn desktop_default_rebound_and_reserved_shortcuts_conflict() {
    let mut kept = groups::Shortcuts::default();
    kept.actions.insert(
        "pick-color".to_owned(),
        vec!["<Control><Shift>c".to_owned()],
    );
    kept.actions.insert("terminal".to_owned(), Vec::new());
    kept.actions.insert(
        "switch-to-workspace-11".to_owned(),
        vec!["<Control><Shift>b".to_owned()],
    );

    let items = [
        asked("rebound", "Copy", "Ctrl+Shift+C"),
        asked("extra-action", "Toggle bar", "Ctrl+Shift+B"),
        asked("record", "Record", "CTRL+SHIFT+Print"),
        asked("scratch", "Scratchpad", "LOGO+grave"),
        asked("vt", "Switch VT", "CTRL+ALT+F1"),
        asked("kill-session", "Reset session", "CTRL+ALT+BackSpace"),
        asked("freed-default", "Open terminal", "LOGO+Return"),
        asked("freed-pick", "Pick color", "SHIFT+LOGO+c"),
    ];
    let refs: Vec<&Asked> = items.iter().collect();
    let proposed = propose_shortcuts("org.example.App", &kept, false, &refs);

    assert_eq!(
        proposed[0],
        Proposed {
            id: "rebound".to_owned(),
            description: "Copy".to_owned(),
            accelerator: String::new(),
            conflict: Some(("<Shift><Control>c".to_owned(), ConflictSource::Desktop)),
        }
    );
    assert_eq!(
        proposed[1].conflict,
        Some(("<Shift><Control>b".to_owned(), ConflictSource::Desktop))
    );
    assert_eq!(proposed[1].accelerator, "");
    assert_eq!(
        proposed[2].conflict,
        Some(("<Shift><Control>Print".to_owned(), ConflictSource::Desktop))
    );
    assert_eq!(
        proposed[3].conflict,
        Some(("<Super>grave".to_owned(), ConflictSource::Desktop))
    );
    assert_eq!(
        proposed[4].conflict,
        Some(("<Control><Alt>F1".to_owned(), ConflictSource::Desktop))
    );
    assert_eq!(
        proposed[5].conflict,
        Some((
            "<Control><Alt>BackSpace".to_owned(),
            ConflictSource::Desktop
        ))
    );
    // Explicitly unbound defaults are free for apps to claim.
    assert_eq!(proposed[6].accelerator, "<Super>Return");
    assert_eq!(proposed[6].conflict, None);
    assert_eq!(proposed[7].accelerator, "<Shift><Super>c");
    assert_eq!(proposed[7].conflict, None);
}

#[test]
fn custom_shortcut_conflicts_produce_warnings_and_unbound_defaults() {
    let mut kept = groups::Shortcuts::default();
    kept.custom.push(CustomShortcut {
        name: "Paste Plain".to_owned(),
        command: "wl-paste".to_owned(),
        accelerator: "<Control><Shift>v".to_owned(),
    });
    kept.custom.push(CustomShortcut {
        name: String::new(),
        command: "clip-copy".to_owned(),
        accelerator: "<Primary><Shift>C".to_owned(),
    });
    kept.custom.push(CustomShortcut {
        name: String::new(),
        command: String::new(),
        accelerator: "<Control><Alt>u".to_owned(),
    });

    let items = [
        asked("paste", "Paste", "Ctrl+Shift+V"),
        asked("copy", "Copy", "Ctrl+Shift+C"),
        asked("unnamed", "Unnamed", "CTRL+ALT+u"),
    ];
    let refs: Vec<&Asked> = items.iter().collect();
    let proposed = propose_shortcuts("org.example.Self", &kept, false, &refs);
    let shown = question_shortcuts(&proposed);

    assert_eq!(proposed[0].accelerator, "");
    assert_eq!(
        proposed[0].conflict,
        Some((
            "<Shift><Control>v".to_owned(),
            ConflictSource::Custom("Paste Plain".to_owned())
        ))
    );
    assert_eq!(shown[0].keys, None);
    let paste_warning = shown[0]
        .conflict
        .as_deref()
        .expect("custom conflict warning");
    assert!(paste_warning.contains("Ctrl+Shift+V"), "{paste_warning}");
    assert!(paste_warning.contains("“Paste Plain”"), "{paste_warning}");

    assert_eq!(
        proposed[1].conflict,
        Some((
            "<Shift><Control>c".to_owned(),
            ConflictSource::Custom("clip-copy".to_owned())
        ))
    );
    assert_eq!(proposed[2].accelerator, "<Control><Alt>u");
    assert_eq!(proposed[2].conflict, None);
}

#[test]
fn disabled_custom_shortcut_without_command_does_not_conflict() {
    let mut kept = groups::Shortcuts::default();
    kept.custom.push(CustomShortcut {
        name: "Disabled".to_owned(),
        command: String::new(),
        accelerator: "<Control><Alt>u".to_owned(),
    });
    kept.custom.push(CustomShortcut {
        name: "Whitespace".to_owned(),
        command: "   ".to_owned(),
        accelerator: "<Control><Alt>b".to_owned(),
    });

    let items = [
        asked("first", "First", "CTRL+ALT+u"),
        asked("second", "Second", "CTRL+ALT+b"),
    ];
    let refs: Vec<&Asked> = items.iter().collect();
    let proposed = propose_shortcuts("org.example.Self", &kept, false, &refs);

    assert_eq!(proposed[0].accelerator, "<Control><Alt>u");
    assert_eq!(proposed[0].conflict, None);
    assert_eq!(proposed[1].accelerator, "<Control><Alt>b");
    assert_eq!(proposed[1].conflict, None);
}

#[test]
fn app_and_batch_conflicts_produce_warnings_and_unbound_defaults() {
    let mut kept = groups::Shortcuts::default();
    kept.apps.push(AppShortcut {
        app_id: "org.example.Other".to_owned(),
        id: "undo".to_owned(),
        description: "Undo".to_owned(),
        accelerator: "<Control><Shift>z".to_owned(),
    });
    kept.apps.push(AppShortcut {
        app_id: "org.example.Self".to_owned(),
        id: "existing".to_owned(),
        description: "Existing".to_owned(),
        accelerator: "<Control><Shift>b".to_owned(),
    });

    let items = [
        asked("undo", "Undo", "Ctrl+Shift+Z"),
        asked("same-app", "Bar", "Ctrl+Shift+B"),
        asked("first-batch", "First", "CTRL+ALT+k"),
        asked("second-batch", "Second", "CTRL+ALT+k"),
        asked("empty", "Empty", ""),
        asked("malformed", "Malformed", "CTRL+"),
    ];
    let refs: Vec<&Asked> = items.iter().collect();
    let proposed = propose_shortcuts("org.example.Self", &kept, false, &refs);
    let shown = question_shortcuts(&proposed);

    assert_eq!(proposed[0].accelerator, "");
    assert_eq!(
        proposed[0].conflict,
        Some((
            "<Shift><Control>z".to_owned(),
            ConflictSource::App("org.example.Other".to_owned())
        ))
    );
    assert_eq!(shown[0].keys, None);
    let app_warning = shown[0].conflict.as_deref().expect("app conflict warning");
    assert!(app_warning.contains("Ctrl+Shift+Z"), "{app_warning}");
    assert!(app_warning.contains("org.example.Other"), "{app_warning}");

    assert_eq!(
        proposed[1].conflict,
        Some(("<Shift><Control>b".to_owned(), ConflictSource::InUse))
    );

    assert_eq!(proposed[2].accelerator, "<Control><Alt>k");
    assert_eq!(shown[2].keys.as_deref(), Some("Ctrl+Alt+K"));
    assert_eq!(shown[2].conflict, None);

    assert_eq!(proposed[3].accelerator, "");
    assert_eq!(
        proposed[3].conflict,
        Some(("<Control><Alt>k".to_owned(), ConflictSource::InUse))
    );
    assert_eq!(shown[3].keys, None);
    assert!(
        shown[3]
            .conflict
            .as_deref()
            .is_some_and(|warning| warning.contains("Ctrl+Alt+K"))
    );

    // Empty and malformed triggers stay unbound without a conflict warning.
    assert_eq!(proposed[4].accelerator, "");
    assert_eq!(shown[4].keys, None);
    assert_eq!(shown[4].conflict, None);
    assert_eq!(proposed[5].accelerator, "");
    assert_eq!(shown[5].keys, None);
    assert_eq!(shown[5].conflict, None);
}

#[test]
fn clipboard_history_conflict_follows_privacy_opt_in() {
    let kept = groups::Shortcuts::default();
    let items = [asked("clip", "Clipboard", "LOGO+v")];
    let refs: Vec<&Asked> = items.iter().collect();

    let disabled = propose_shortcuts("org.example.App", &kept, false, &refs);
    assert_eq!(disabled[0].accelerator, "<Super>v");
    assert_eq!(disabled[0].conflict, None);

    let enabled = propose_shortcuts("org.example.App", &kept, true, &refs);
    assert_eq!(enabled[0].accelerator, "");
    assert_eq!(
        enabled[0].conflict,
        Some(("<Super>v".to_owned(), ConflictSource::Desktop))
    );
}

#[test]
fn stored_control_byte_in_config_does_not_panic_during_matching() {
    assert!(!accelerators_match("<Control>a\0b", "<Control>a"));
    assert!(!accelerators_match("", "<Control>a"));
    assert!(accelerators_match("<Primary><Shift>C", "<Shift><Control>c"));
}

#[test]
fn validate_create_enforces_max_sessions_and_duplicate_paths() {
    assert!(validate_create(0, false, "/session/0").is_ok());
    assert!(validate_create(MAX_SESSIONS - 1, false, "/session/last").is_ok());

    let (kind, _) =
        validate_create(MAX_SESSIONS, false, "/session/over").expect_err("full table must fail");
    assert_eq!(kind, error::LIMITS_EXCEEDED);

    let (kind, _) = validate_create(MAX_SESSIONS, true, "/session/dup")
        .expect_err("duplicate path must return InvalidArgs");
    assert_eq!(kind, error::INVALID_ARGS);
}
#[test]
fn close_session_clears_held_shortcuts_immediately() {
    let cancel_bind = std::cell::RefCell::new(Vec::new());
    let held = std::cell::RefCell::new(vec![Held {
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Control>m".to_owned(),
        shortcut: None,
    }]);
    super::close_session_state(&cancel_bind, &held);
    assert!(
        held.borrow().is_empty(),
        "closing a global shortcuts session must clear held shortcuts even while an extra Rc<AppSession> exists"
    );
}

#[test]
fn configure_shortcuts_is_rate_limited_by_cooldown() {
    let mut last = None;
    let t0 = std::time::Instant::now();
    assert!(allow_configure(&mut last, t0));
    assert!(!allow_configure(&mut last, t0 + CONFIGURE_COOLDOWN / 2));
    assert!(allow_configure(&mut last, t0 + CONFIGURE_COOLDOWN));
}

#[test]
fn activation_token_validates_and_bounds_option_values() {
    assert_eq!(activation_token(&Properties::new()), None);
    let empty = Properties::from([("activation_token".to_owned(), portal::owned(""))]);
    assert_eq!(activation_token(&empty), None);
    let control = Properties::from([("activation_token".to_owned(), portal::owned("tok\n1"))]);
    assert_eq!(activation_token(&control), None);
    let nul = Properties::from([("activation_token".to_owned(), portal::owned("tok\0a"))]);
    assert_eq!(activation_token(&nul), None);
    let oversized = Properties::from([(
        "activation_token".to_owned(),
        portal::owned("x".repeat(300)),
    )]);
    assert_eq!(activation_token(&oversized), None);
    let valid = Properties::from([("activation_token".to_owned(), portal::owned("tok-abc-123"))]);
    assert_eq!(activation_token(&valid).as_deref(), Some("tok-abc-123"));
}

#[test]
fn settings_command_forwards_activation_token_and_clears_when_absent() {
    use std::ffi::OsStr;

    let with_token = settings_command(Some("token-xyz"));
    let envs: Vec<(&OsStr, Option<&OsStr>)> = with_token.get_envs().collect();
    assert!(envs.contains(&(
        OsStr::new("XDG_ACTIVATION_TOKEN"),
        Some(OsStr::new("token-xyz"))
    )));

    let without_token = settings_command(None);
    let envs: Vec<(&OsStr, Option<&OsStr>)> = without_token.get_envs().collect();
    assert!(envs.contains(&(OsStr::new("XDG_ACTIVATION_TOKEN"), None)));
}

#[test]
fn saved_and_kept_descriptions_update_without_clobbering_other_apps() {
    let mut apps = vec![
        AppShortcut {
            app_id: "org.example.Pulse".to_owned(),
            id: "pause".to_owned(),
            description: "Pause".to_owned(),
            accelerator: "<Control><Alt>p".to_owned(),
        },
        AppShortcut {
            app_id: "org.example.Other".to_owned(),
            id: "pause".to_owned(),
            description: "Other Pause".to_owned(),
            accelerator: String::new(),
        },
    ];
    let mut updates = std::collections::HashMap::new();
    updates.insert("pause".to_owned(), "Pause / Unpause".to_owned());
    assert!(apply_kept_descriptions(
        &mut apps,
        "org.example.Pulse",
        &updates
    ));
    assert!(!apply_kept_descriptions(
        &mut apps,
        "org.example.Pulse",
        &updates
    ));
    assert_eq!(apps[0].description, "Pause / Unpause");
    assert_eq!(apps[0].accelerator, "<Control><Alt>p");
    assert_eq!(apps[1].description, "Other Pause");

    let added = vec![AppShortcut {
        app_id: "org.example.Pulse".to_owned(),
        id: "play".to_owned(),
        description: "Play / Restart".to_owned(),
        accelerator: String::new(),
    }];
    let mut shortcuts = groups::Shortcuts {
        apps,
        ..groups::Shortcuts::default()
    };
    assert!(apply_saved_shortcuts(
        &mut shortcuts,
        "org.example.Pulse",
        &added
    ));
    assert_eq!(shortcuts.apps.len(), 3);
    assert_eq!(shortcuts.apps[2].description, "Play / Restart");
}

#[test]
fn refused_retry_ids_only_selects_non_conflicting_refused_entries() {
    let mut kept = groups::Shortcuts::default();
    kept.actions
        .insert("pick-color".to_owned(), vec!["<Control><Alt>d".to_owned()]);
    let held = vec![
        Held {
            id: "free-race".to_owned(),
            description: "Free".to_owned(),
            accelerator: "<Control><Alt>c".to_owned(),
            shortcut: None,
        },
        Held {
            id: "still-desktop".to_owned(),
            description: "Desktop".to_owned(),
            accelerator: "<Control><Alt>d".to_owned(),
            shortcut: None,
        },
        Held {
            id: "already-bound".to_owned(),
            description: "Bound".to_owned(),
            accelerator: "<Control><Alt>b".to_owned(),
            shortcut: None,
        },
    ];
    let changed = vec![
        "free-race".to_owned(),
        "still-desktop".to_owned(),
        "already-bound".to_owned(),
    ];
    let refused =
        std::collections::HashSet::from(["free-race".to_owned(), "still-desktop".to_owned()]);
    let retry = refused_retry_ids(&held, &changed, &refused, &kept, false);
    assert_eq!(
        retry,
        vec![("free-race".to_owned(), "<Control><Alt>c".to_owned())]
    );
}

#[test]
fn is_denied_app_matches_persisted_ids_and_ignores_empty() {
    let denied = vec![
        String::new(),
        "org.example.Talk".to_owned(),
        "org.example.Notes".to_owned(),
    ];
    assert!(is_denied_app("org.example.Talk", &denied));
    assert!(is_denied_app("org.example.Notes", &denied));
    assert!(!is_denied_app("org.example.Other", &denied));
    assert!(!is_denied_app("", &denied));
}

#[test]
fn record_denied_app_deduplicates_rejects_empty_and_caps_at_max() {
    let mut denied = Vec::new();
    assert!(!record_denied_app(&mut denied, ""));
    assert_eq!(denied, [""; 0]);

    assert!(record_denied_app(&mut denied, "org.example.App0"));
    assert!(!record_denied_app(&mut denied, "org.example.App0"));
    assert_eq!(denied, ["org.example.App0"]);

    for index in 1..MAX_DENIED_APPS {
        assert!(record_denied_app(
            &mut denied,
            &format!("org.example.App{index}")
        ));
    }
    assert_eq!(denied.len(), MAX_DENIED_APPS);
    assert!(!record_denied_app(&mut denied, "org.example.Overflow"));
    assert_eq!(denied.len(), MAX_DENIED_APPS);
}

#[test]
fn save_allowed_and_clear_denied_app_remove_app_from_denied_apps() {
    let mut denied = vec![
        "org.example.Talk".to_owned(),
        "org.example.Notes".to_owned(),
        "org.example.Talk".to_owned(),
    ];
    assert!(!clear_denied_app(&mut denied, ""));
    assert!(!clear_denied_app(&mut denied, "org.example.Missing"));
    assert!(clear_denied_app(&mut denied, "org.example.Talk"));
    assert_eq!(denied, ["org.example.Notes"]);

    let mut shortcuts = groups::Shortcuts {
        denied_apps: vec![
            "org.example.Pulse".to_owned(),
            "org.example.Other".to_owned(),
        ],
        ..groups::Shortcuts::default()
    };
    let granted = vec![AppShortcut {
        app_id: "org.example.Pulse".to_owned(),
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Control><Alt>m".to_owned(),
    }];
    assert!(apply_saved_shortcuts(
        &mut shortcuts,
        "org.example.Pulse",
        &granted
    ));
    assert_eq!(shortcuts.denied_apps, ["org.example.Other"]);
    assert_eq!(shortcuts.apps, granted);
}

#[test]
fn classify_ask_outcome_persists_only_active_explicit_refusal() {
    assert_eq!(
        classify_ask_outcome(Some(true), true, "org.example.Talk"),
        AskOutcome::Grant
    );
    assert_eq!(
        classify_ask_outcome(Some(true), false, "org.example.Talk"),
        AskOutcome::Aborted
    );
    assert_eq!(
        classify_ask_outcome(Some(false), true, "org.example.Talk"),
        AskOutcome::Deny { persist: true }
    );
    assert_eq!(
        classify_ask_outcome(Some(false), true, ""),
        AskOutcome::Deny { persist: false }
    );
    assert_eq!(
        classify_ask_outcome(Some(false), false, "org.example.Talk"),
        AskOutcome::Aborted
    );
    assert_eq!(
        classify_ask_outcome(None, true, "org.example.Talk"),
        AskOutcome::Aborted
    );
    assert_eq!(
        classify_ask_outcome(None, false, "org.example.Talk"),
        AskOutcome::Aborted
    );
}
