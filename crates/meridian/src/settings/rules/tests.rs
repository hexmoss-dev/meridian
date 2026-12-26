use super::*;

#[test]
fn a_rule_is_kept_within_what_a_rule_can_do() {
    let kept = groups::WindowRules {
        rules: vec![
            groups::WindowRule {
                app_id: "org.example.Chat".to_owned(),
                workspace: Some(3),
                width: Some(800),
                above: true,
                opacity: Some(0.05),
                ..groups::WindowRule::default()
            },
            groups::WindowRule {
                title: "Picture".to_owned(),
                workspace: Some(0),
                width: Some(0),
                height: Some(300),
                x: Some(-20),
                y: Some(40),
                opacity: Some(1.0),
                titlebar: Some(false),
                ..groups::WindowRule::default()
            },
        ],
    };
    let read = read_window_rules(&kept);
    assert_eq!(
        read[0],
        WindowRule {
            app_id: "org.example.Chat".to_owned(),
            workspace: Some(3),
            above: true,
            opacity: Some(MIN_OPACITY),
            ..WindowRule::default()
        }
    );
    assert_eq!(
        read[1],
        WindowRule {
            title: "Picture".to_owned(),
            position: Some((-20, 40)),
            titlebar: Some(false),
            ..WindowRule::default()
        }
    );
}

#[test]
fn matching_rules_add_up_later_ones_winning() {
    let rules = [
        WindowRule {
            app_id: "org.example.Chat".to_owned(),
            workspace: Some(2),
            sticky: true,
            ..WindowRule::default()
        },
        WindowRule {
            title: "Call".to_owned(),
            workspace: Some(4),
            size: Some((400, 300)),
            ..WindowRule::default()
        },
        WindowRule {
            app_id: "org.example.Other".to_owned(),
            above: true,
            ..WindowRule::default()
        },
    ];
    let rule = window_rule(&rules, "ORG.example.chat", "Call with a friend", "").unwrap();
    assert_eq!(rule.workspace, Some(4));
    assert_eq!(rule.size, Some((400, 300)));
    assert!(rule.sticky && !rule.above);
    assert_eq!(
        window_rule(&rules, "org.example.Chat", "Messages", "")
            .unwrap()
            .workspace,
        Some(2)
    );
    assert!(window_rule(&rules, "org.example.Mail", "Inbox", "").is_none());
}

#[test]
fn a_rule_with_a_tag_matches_only_windows_given_it() {
    let rules = [WindowRule {
        app_id: "org.example.Mail".to_owned(),
        tag: "composer".to_owned(),
        above: true,
        ..WindowRule::default()
    }];
    let matched = |title, tag| window_rule(&rules, "org.example.Mail", title, tag).is_some();
    assert!(matched("New Message", "composer"));
    assert!(matched("Re: Lunch", "composer"));
    assert!(!matched("Inbox", "main window"));
    assert!(!matched("Inbox", ""));
}

#[test]
fn refresh_cap_ignores_zero_and_later_rule_wins() {
    let kept = groups::WindowRules {
        rules: vec![
            groups::WindowRule {
                app_id: "org.example.Game".to_owned(),
                refresh_cap: Some(60),
                ..groups::WindowRule::default()
            },
            groups::WindowRule {
                title: "Cutscene".to_owned(),
                refresh_cap: Some(30),
                ..groups::WindowRule::default()
            },
            groups::WindowRule {
                title: "Invalid".to_owned(),
                refresh_cap: Some(0),
                ..groups::WindowRule::default()
            },
        ],
    };
    let rules = read_window_rules(&kept);
    assert_eq!(rules[0].refresh_cap, Some(60));
    assert_eq!(rules[1].refresh_cap, Some(30));
    assert_eq!(rules[2].refresh_cap, None);

    let merged = window_rule(&rules, "org.example.Game", "Cutscene", "").unwrap();
    assert_eq!(merged.refresh_cap, Some(30));

    let fallback = window_rule(&rules, "org.example.Game", "Invalid", "").unwrap();
    assert_eq!(fallback.refresh_cap, Some(60));
}

#[test]
fn workspace_rule_is_capped_at_max_workspaces() {
    let kept = groups::WindowRules {
        rules: vec![
            groups::WindowRule {
                app_id: "org.example.Huge".to_owned(),
                workspace: Some(u32::MAX),
                ..groups::WindowRule::default()
            },
            groups::WindowRule {
                app_id: "org.example.Many".to_owned(),
                workspace: Some(1000),
                ..groups::WindowRule::default()
            },
        ],
    };
    let rules = read_window_rules(&kept);
    assert_eq!(rules[0].workspace, Some(32));
    assert_eq!(rules[1].workspace, Some(32));
}
