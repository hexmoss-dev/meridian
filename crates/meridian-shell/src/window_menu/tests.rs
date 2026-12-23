use std::collections::HashMap;

use zbus::zvariant::Value;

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
    let told = Value::from(HashMap::from([
        ("window", Value::from(asked.window)),
        ("output", Value::from(asked.output.as_str())),
        ("x", Value::from(asked.x)),
        ("y", Value::from(asked.y)),
        ("above", Value::from(asked.above)),
        ("sticky", Value::from(asked.sticky)),
        ("maximized", Value::from(asked.maximized)),
        ("can-maximize", Value::from(asked.can_maximize)),
        ("workspace", Value::from(asked.workspace)),
        ("workspaces", Value::from(asked.workspaces)),
    ]));
    let told = told.try_to_owned().expect("no file descriptors");
    assert_eq!(Asked::from_value(told), Some(asked));
    let none = Value::from(HashMap::<&str, Value>::new());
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

fn payload(maximized: bool, can_maximize: Option<bool>) -> OwnedValue {
    let mut map = HashMap::from([
        ("window", Value::from(7_u32)),
        ("output", Value::from("HEADLESS-1")),
        ("x", Value::from(10.0_f64)),
        ("y", Value::from(20.0_f64)),
        ("above", Value::from(false)),
        ("sticky", Value::from(false)),
        ("maximized", Value::from(maximized)),
        ("workspace", Value::from(1_u32)),
        ("workspaces", Value::from(2_u32)),
    ]);
    if let Some(allowed) = can_maximize {
        map.insert("can-maximize", Value::from(allowed));
    }
    Value::from(map)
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
