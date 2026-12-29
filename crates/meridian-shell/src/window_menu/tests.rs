use std::collections::HashMap;

use zbus::Variant;

use super::*;

fn asked(workspace: u32, sticky: bool) -> Asked {
    Asked {
        window: 7,
        output: "HEADLESS-1".to_owned(),
        x: 10.0,
        y: 20.0,
        above: false,
        sticky,
        maximized: true,
        can_maximize: true,
        workspace,
        workspaces: 3,
    }
}

fn labels(sections: &[Vec<MenuItem<Message>>]) -> Vec<String> {
    sections
        .iter()
        .flatten()
        .map(|item| item.label().to_owned())
        .collect()
}

#[test]
fn what_meridian_tells_is_read() {
    let asked = asked(2, false);
    let told = Variant::from(HashMap::from([
        ("window", Variant::from(asked.window)),
        ("output", Variant::from(asked.output.as_str())),
        ("x", Variant::from(asked.x)),
        ("y", Variant::from(asked.y)),
        ("above", Variant::from(asked.above)),
        ("sticky", Variant::from(asked.sticky)),
        ("maximized", Variant::from(asked.maximized)),
        ("can-maximize", Variant::from(asked.can_maximize)),
        ("workspace", Variant::from(asked.workspace)),
        ("workspaces", Variant::from(asked.workspaces)),
    ]));
    let told = told.try_to_owned().expect("no file descriptors");
    assert_eq!(Asked::from_value(told), Some(asked));
    let none = Variant::from(HashMap::<&str, Variant>::new());
    assert_eq!(
        Asked::from_value(none.try_to_owned().expect("no file descriptors")),
        None
    );
}

#[test]
fn moves_are_offered_only_where_there_is_a_workspace_to_go_to() {
    assert_eq!(
        labels(&sections(&asked(1, false))),
        [
            "Minimize",
            "Restore",
            "Always on Top",
            "On Every Workspace",
            "Move to Workspace Right",
            "Close"
        ]
    );
    assert!(labels(&sections(&asked(3, false))).contains(&"Move to Workspace Left".to_owned()));
    assert!(!labels(&sections(&asked(3, false))).contains(&"Move to Workspace Right".to_owned()));
    assert!(
        !labels(&sections(&asked(2, true)))
            .iter()
            .any(|label| label.starts_with("Move"))
    );
    assert!(
        !labels(&sections(&asked(0, false)))
            .iter()
            .any(|label| label.starts_with("Move"))
    );
}

fn payload(maximized: bool, can_maximize: Option<bool>) -> OwnedVariant {
    let mut map = HashMap::from([
        ("window", Variant::from(7_u32)),
        ("output", Variant::from("HEADLESS-1")),
        ("x", Variant::from(10.0_f64)),
        ("y", Variant::from(20.0_f64)),
        ("above", Variant::from(false)),
        ("sticky", Variant::from(false)),
        ("maximized", Variant::from(maximized)),
        ("workspace", Variant::from(1_u32)),
        ("workspaces", Variant::from(2_u32)),
    ]);
    if let Some(allowed) = can_maximize {
        map.insert("can-maximize", Variant::from(allowed));
    }
    Variant::from(map)
        .try_to_owned()
        .expect("no file descriptors")
}

fn item_enabled(sections: &[Vec<MenuItem<Message>>], wanted: &str) -> bool {
    sections
        .iter()
        .flatten()
        .find(|item| item.label() == wanted)
        .unwrap_or_else(|| panic!("missing menu item {wanted:?}"))
        .is_enabled()
}

#[test]
fn non_maximizable_window_disables_maximize_and_keeps_restore_enabled() {
    let fixed = Asked::from_value(payload(false, Some(false))).expect("fixed payload");
    assert!(!item_enabled(&sections(&fixed), "Maximize"));
    assert!(item_enabled(&sections(&fixed), "Minimize"));

    let resizable = Asked::from_value(payload(false, Some(true))).expect("resizable payload");
    assert!(item_enabled(&sections(&resizable), "Maximize"));

    let legacy = Asked::from_value(payload(false, None)).expect("payload without can-maximize");
    assert!(item_enabled(&sections(&legacy), "Maximize"));

    let maximized = Asked::from_value(payload(true, Some(false))).expect("maximized payload");
    assert!(item_enabled(&sections(&maximized), "Restore"));
}
