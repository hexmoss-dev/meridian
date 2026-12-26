use std::num::NonZeroU32;

use accesskit::{
    Action, ActionData, ActionRequest, Node as Described, Role as Kind, Toggled, TreeId,
};
use meridian_canvas::NodeId;
use meridian_style::{Choices, Style};

use super::{Asked, Role, Within, act, popup_space, tree};
use crate::{
    WidgetAccess, WidgetInput, WidgetLayout,
    controls::{check, progress, slider},
    dialog::{Answer, alert, form_dialog, scrim},
    draw::drawn,
    entry::Secret,
    menu::{MenuItem, menu},
    rows::{Steps, combo_row, list_row, search_entry, spin_row, switch_row},
    tree::Node,
    view::{Keysym, Side, View, entry, label, password_entry},
};

#[derive(Clone, Debug, PartialEq)]
enum Told {
    Flipped,
    Opened,
    Picked(usize),
    Slid(f32),
    Closed,
}

fn style() -> Style {
    Style::new(Choices::default())
}

fn described(view: impl Into<View<Told>>) -> (Node<Told>, Vec<Described>) {
    let view = view.into();
    let node = drawn(view, 600.0, 400.0);
    let update = tree(&node, (Role::Window, "Settings"), None, &[]);
    let nodes = update.nodes.into_iter().map(|(_, node)| node).collect();
    (node, nodes)
}

fn with(nodes: &[Described], kind: Kind) -> Vec<&Described> {
    nodes.iter().filter(|node| node.role() == kind).collect()
}

fn asked(
    root: &mut Node<Told>,
    kind: Kind,
    action: Action,
    data: Option<ActionData>,
) -> Option<Told> {
    let update = tree(root, (Role::Window, ""), None, &[]);
    let (target, _) = update.nodes.iter().find(|(_, node)| node.role() == kind)?;
    let request = ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: *target,
        data,
    };
    match act(root, &request)? {
        Asked::Told(told) => told.into_iter().next(),
        Asked::Picked(told, _) => Some(told),
        Asked::Open(_, told) => told,
        Asked::Focus(_)
        | Asked::Ran
        | Asked::PickedRan(_)
        | Asked::Switch(_, _)
        | Asked::ToggleReveal(_)
        | Asked::ToggleExpand(_) => None,
    }
}

#[test]
fn a_switch_row_is_a_switch_named_by_its_title_that_flips_when_clicked() {
    let row = View::from(switch_row("Wi-Fi", true, Told::Flipped).subtitle("Connect to networks"))
        .styled_in(&style());
    let (mut root, nodes) = described(row);
    let switches = with(&nodes, Kind::Switch);
    assert_eq!(switches.len(), 1);
    assert_eq!(switches[0].label(), Some("Wi-Fi"));
    assert_eq!(switches[0].description(), Some("Connect to networks"));
    assert_eq!(switches[0].toggled(), Some(Toggled::True));
    assert!(switches[0].supports_action(Action::Click));
    assert_eq!(
        asked(&mut root, Kind::Switch, Action::Click, None),
        Some(Told::Flipped)
    );
}

#[test]
fn a_check_drawn_in_a_row_pressed_makes_the_row_a_check_box() {
    let row = View::from(
        list_row("Bold")
            .suffix(check(false))
            .on_press(Told::Flipped),
    )
    .styled_in(&style());
    let (_, nodes) = described(row);
    let boxes = with(&nodes, Kind::CheckBox);
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].label(), Some("Bold"));
    assert_eq!(boxes[0].toggled(), Some(Toggled::False));
    assert_eq!(with(&nodes, Kind::Button), [] as [&Described; 0]);
}

#[test]
fn a_mixed_check_exposes_mixed_toggled_state_standalone_and_in_a_row() {
    use crate::controls::{CheckState, check_state};

    let standalone = check_state::<Told>(CheckState::Mixed)
        .accessible_name("Documents")
        .on_press(Told::Flipped)
        .styled_in(&style());
    let (mut root, nodes) = described(standalone);
    let boxes = with(&nodes, Kind::CheckBox);
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].label(), Some("Documents"));
    assert_eq!(boxes[0].toggled(), Some(Toggled::Mixed));
    assert_eq!(
        asked(&mut root, Kind::CheckBox, Action::Click, None),
        Some(Told::Flipped)
    );

    let row = View::from(
        list_row("Media")
            .prefix(check_state(CheckState::Mixed))
            .on_press(Told::Flipped),
    )
    .styled_in(&style());
    let (mut row_root, row_nodes) = described(row);
    let row_boxes = with(&row_nodes, Kind::CheckBox);
    assert_eq!(row_boxes.len(), 1);
    assert_eq!(row_boxes[0].label(), Some("Media"));
    assert_eq!(row_boxes[0].toggled(), Some(Toggled::Mixed));
    assert_eq!(
        asked(&mut row_root, Kind::CheckBox, Action::Click, None),
        Some(Told::Flipped)
    );
}

#[test]
fn a_progress_bar_tells_how_far_along_it_is_and_nothing_sets_it() {
    let style = style();
    let (_, nodes) = described(progress(style.accent.background, 0.25));
    let bars = with(&nodes, Kind::ProgressIndicator);
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].numeric_value(), Some(25.0));
    assert_eq!(bars[0].max_numeric_value(), Some(100.0));
    assert!(!bars[0].supports_action(Action::SetValue));
}

#[test]
fn a_slider_tells_its_value_and_is_set_and_stepped() {
    let (mut root, nodes) =
        described(slider(0.5, |value, _| Told::Slid(value)).styled_in(&style()));
    let sliders = with(&nodes, Kind::Slider);
    assert_eq!(sliders.len(), 1);
    assert_eq!(sliders[0].numeric_value(), Some(50.0));
    assert_eq!(
        asked(&mut root, Kind::Slider, Action::Increment, None),
        Some(Told::Slid(0.55))
    );
    assert_eq!(
        asked(
            &mut root,
            Kind::Slider,
            Action::SetValue,
            Some(ActionData::NumericValue(140.0))
        ),
        Some(Told::Slid(1.0))
    );
    let value = root_value(&root);
    assert_eq!(value.keyed(Keysym::End), Some(Told::Slid(1.0)));
    assert_eq!(value.keyed(Keysym::Page_Down), Some(Told::Slid(0.4)));
    assert_eq!(value.keyed(Keysym::a), None);
}

fn root_value(node: &Node<Told>) -> &super::Value<Told> {
    node.handlers
        .get()
        .and_then(|h| h.access.as_ref())
        .and_then(|access| access.value.as_ref())
        .or_else(|| node.children.iter().map(root_value).next())
        .expect("an adjustable view")
}

#[test]
fn a_combo_row_is_collapsed_and_expanding_it_opens_its_menu() {
    let choices = ["Left".to_owned(), "Right".to_owned()];
    let row = View::from(combo_row("Hand", &choices, 1, Told::Picked).on_open(Told::Opened))
        .styled_in(&style());
    let (mut root, nodes) = described(row);
    let combos = with(&nodes, Kind::ComboBox);
    assert_eq!(combos.len(), 1);
    assert_eq!(combos[0].label(), Some("Hand"));
    assert_eq!(combos[0].value(), Some("Right"));
    assert_eq!(combos[0].is_expanded(), Some(false));
    assert!(combos[0].supports_action(Action::Expand));
    assert!(with(&nodes, Kind::Menu).is_empty(), "the menu is closed");
    let update = tree(&root, (Role::Window, ""), None, &[]);
    let (target, _) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Kind::ComboBox)
        .expect("the combo row");
    let request = ActionRequest {
        action: Action::Expand,
        target_tree: TreeId::ROOT,
        target_node: *target,
        data: None,
    };
    let Some(Asked::Open(row, told)) = act(&mut root, &request) else {
        panic!("expanding it opens its menu");
    };
    assert_eq!(told, Some(Told::Opened));
    assert!(root.open_popover(row, false));
    assert!(root.popover_open_within());
    let update = tree(&root, (Role::Window, ""), None, &[]);
    let expanded = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Kind::ComboBox)
        .and_then(|(_, node)| node.is_expanded());
    assert_eq!(expanded, Some(true));
}

#[test]
fn a_menu_is_told_with_its_items() {
    let menu = menu([[
        MenuItem::new("Rename", Told::Opened),
        MenuItem::new("Forget", Told::Closed),
    ]])
    .styled_in(&style());
    let (root, nodes) = described(menu);
    assert_eq!(with(&nodes, Kind::Menu).len(), 1);
    let items = with(&nodes, Kind::MenuItem);
    let labels: Vec<_> = items
        .iter()
        .flat_map(|item| item.children())
        .filter_map(|child| label_text(&root, *child))
        .collect();
    assert_eq!(labels, ["Rename", "Forget"]);
}

#[test]
fn a_button_is_named_by_its_words_and_one_pressed_around_others_holds_them() {
    let clock = crate::overlay![label("12:00")]
        .on_press(Told::Opened)
        .popover(Side::Bottom, label("Wednesday"));
    let light = crate::overlay![label("Night Light")].on_press(Told::Flipped);
    let card = crate::overlay![light].on_press(Told::Closed);
    let (_, nodes) = described(crate::overlay![clock, card]);
    let names: Vec<_> = with(&nodes, Kind::Button)
        .iter()
        .map(|button| button.label())
        .collect();
    assert_eq!(names, [Some("12:00"), Some("Night Light")]);
    assert_eq!(with(&nodes, Kind::Group).len(), 1);
}

#[test]
fn what_a_popover_shows_is_framed_where_its_popup_is_on_the_surface() {
    let anchor = NodeId(NonZeroU32::new(7).unwrap());
    let space = popup_space(0, Some(anchor));
    let origins = [(space, (100.0, 50.0))];
    let surface = Within {
        origins: &origins,
        ..Within::SURFACE
    };
    let popup = surface.popup(Some(anchor));
    assert_eq!(
        (popup.frame.x, popup.frame.y, popup.space),
        (100.0, 50.0, space)
    );
    let unplaced = surface.popup(Some(NodeId(NonZeroU32::new(8).unwrap())));
    assert_eq!((unplaced.frame.x, unplaced.frame.y), (0.0, 0.0));
}

#[test]
fn a_field_called_nothing_else_is_called_by_its_placeholder() {
    let (_, nodes) = described(entry::<Told>("").placeholder("Search"));
    assert_eq!(with(&nodes, Kind::TextInput)[0].label(), Some("Search"));
}

#[test]
fn a_search_field_given_no_placeholder_is_called_search() {
    let (_, nodes) = described(search_entry::<Told>("", "", |_| Told::Closed));
    assert_eq!(with(&nodes, Kind::SearchInput)[0].label(), Some("Search"));
}

#[test]
fn a_spin_row_holds_its_field_and_buttons_under_its_title() {
    let row = spin_row("Columns", 4.0, Steps::new(1.0, 8.0, 1.0), |_| Told::Closed);
    let (_, nodes) = described(View::from(row).styled_in(&style()));
    let groups = with(&nodes, Kind::Group);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].label(), Some("Columns"));
    let held = groups[0].children();
    let buttons: Vec<_> = nodes
        .iter()
        .filter(|node| node.role() == Kind::Button)
        .collect();
    assert_eq!(buttons.len(), 2);
    assert_eq!(
        held.len(),
        4,
        "its title, the field and both buttons: {held:?}"
    );
}

#[test]
fn a_form_dialog_that_cannot_be_answered_yet_tells_of_its_button() {
    let dialog: View<Told> = form_dialog("Add Account", label("Full Name"))
        .width(420.0)
        .cancel("Cancel", Told::Closed)
        .confirm("Add", None)
        .into();
    let (_, nodes) = described(dialog.styled_in(&style()));
    let add = with(&nodes, Kind::Button)
        .into_iter()
        .find(|button| button.label() == Some("Add"))
        .expect("the Add button told");
    assert!(add.is_disabled());
}

fn label_text(root: &Node<Told>, id: accesskit::NodeId) -> Option<String> {
    tree(root, (Role::Window, ""), None, &[])
        .nodes
        .into_iter()
        .find(|(listed, _)| *listed == id)
        .and_then(|(_, node)| node.value().map(str::to_owned))
}

#[test]
fn a_password_is_never_told_and_a_shade_is_left_out() {
    let secret = Secret::from("hunter2");
    let field = password_entry::<Told>(&secret).accessible_name("Password");
    let dialog = View::from(alert("Join").content(field).answer(
        "Cancel",
        Answer::Plain,
        Told::Closed,
    ))
    .styled_in(&style());
    let (_, nodes) = described(crate::overlay![
        scrim(Some(Told::Closed)).styled_in(&style()),
        dialog,
    ]);
    let passwords = with(&nodes, Kind::PasswordInput);
    assert_eq!(passwords.len(), 1);
    assert_eq!(passwords[0].label(), Some("Password"));
    assert_eq!(passwords[0].value(), None);
    assert_eq!(with(&nodes, Kind::AlertDialog)[0].label(), Some("Join"));
    let buttons = with(&nodes, Kind::Button);
    assert_eq!(buttons.len(), 1, "only the answer, not the shade");
}

#[test]
fn modal_dialog_hides_and_blocks_underlying_views_in_accessibility_tree() {
    use crate::button;

    let background = View::from(crate::column![
        button("Desktop").on_press(Told::Opened),
        button("Home").on_press(Told::Flipped),
    ]);
    let (bg_root, _) = described(background.styled_in(&style()));
    let bg_tree = tree(&bg_root, (Role::Window, ""), None, &[]);
    let bg_desktop_id = bg_tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Kind::Button && n.label() == Some("Desktop"))
        .map(|(id, _)| *id)
        .expect("background Desktop button");

    let dialog = View::from(
        alert("Preferences")
            .content(button("Desktop").on_press(Told::Closed))
            .answer("Done", Answer::Plain, Told::Closed),
    )
    .styled_in(&style());
    let with_modal = crate::overlay![
        View::from(crate::column![
            button("Desktop").on_press(Told::Opened),
            button("Home").on_press(Told::Flipped),
        ])
        .styled_in(&style()),
        scrim(Some(Told::Closed)).styled_in(&style()),
        dialog,
    ];
    let (mut modal_root, modal_nodes) = described(with_modal);
    let buttons = with(&modal_nodes, Kind::Button);
    let names: Vec<_> = buttons.iter().filter_map(|b| b.label()).collect();
    assert_eq!(
        names,
        ["Desktop", "Done"],
        "background sidebar and duplicate views must be excluded behind a modal dialog"
    );
    let modal_dialog = with(&modal_nodes, Kind::AlertDialog);
    assert_eq!(modal_dialog.len(), 1);
    assert!(
        modal_dialog[0]
            .bounds()
            .is_some_and(|b| b.x0 > 0.0 || b.y0 > 0.0),
        "modal dialog must preserve surface-relative bounds when scoped"
    );
    let stale_request = ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: bg_desktop_id,
        data: None,
    };
    assert!(
        act(&mut modal_root, &stale_request).is_none(),
        "stale action targeting a background node behind an active modal must be ignored"
    );
}

#[test]
fn clicking_a_view_fires_ancestor_picked_handlers() {
    use crate::button;

    let mut keep: View<Told> = button("Keep").on_press(Told::Flipped).into();
    keep.handlers_mut().keeps_popover = true;
    let panel: View<Told> = crate::column![button("Pick").on_press(Told::Opened), keep,]
        .on_pick_within(Told::Closed)
        .modal()
        .into();
    let (mut root, _) = described(panel.styled_in(&style()));
    let update = tree(&root, (Role::Window, ""), None, &[]);
    let target_of = |name: &str| {
        update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Kind::Button && node.label() == Some(name))
            .map(|(id, _)| *id)
            .expect(name)
    };
    let click = |target| ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    };
    let Some(Asked::Told(picked)) = act(&mut root, &click(target_of("Pick"))) else {
        panic!("clicking Pick should deliver its message and ancestor picked");
    };
    assert_eq!(picked, vec![Told::Opened, Told::Closed]);
    let Some(Asked::Told(kept)) = act(&mut root, &click(target_of("Keep"))) else {
        panic!("clicking Keep should deliver only its own message");
    };
    assert_eq!(kept, vec![Told::Flipped]);
}

#[test]
fn accessible_terminal_is_lazy_and_builds_text_runs_and_selection() {
    use std::{cell::Cell, rc::Rc};

    let builds = Rc::new(Cell::new(0_usize));
    let builds_cb = Rc::clone(&builds);
    let handle = super::AccessHandle::new();
    let notified = Rc::new(Cell::new(0_usize));
    let notified_cb = Rc::clone(&notified);
    let view: View<Told> = crate::view::empty()
        .min_size(200.0, 100.0)
        .accessible_terminal(handle.clone(), move || {
            builds_cb.set(builds_cb.get() + 1);
            super::AccessibleTerminal {
                name: Some("Shell".to_owned()),
                runs: vec![
                    super::AccessibleTextRun {
                        text: "$ ls".to_owned(),
                        bounds: [0.0, 0.0, 40.0, 16.0],
                        character_lengths: vec![1, 1, 1, 1],
                        character_positions: vec![0.0, 10.0, 20.0, 30.0],
                        character_widths: vec![10.0; 4],
                    },
                    super::AccessibleTextRun {
                        text: "ok".to_owned(),
                        bounds: [0.0, 16.0, 20.0, 16.0],
                        character_lengths: vec![1, 1],
                        character_positions: vec![0.0, 10.0],
                        character_widths: vec![10.0; 2],
                    },
                ],
                selection: Some((
                    super::AccessibleTextPosition {
                        run_index: 0,
                        character_index: 2,
                    },
                    super::AccessibleTextPosition {
                        run_index: 1,
                        character_index: 1,
                    },
                )),
            }
        });
    let root = drawn(view.styled_in(&style()), 200.0, 100.0);
    assert_eq!(builds.get(), 0, "terminal builder must not run during draw");

    let notify: Rc<dyn Fn()> = Rc::new(move || notified_cb.set(notified_cb.get() + 1));
    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    super::bind_handles(&root, &notify, &noop);
    handle.notify_changed();
    assert_eq!(notified.get(), 1);

    let update = tree(&root, (Role::Window, ""), None, &[]);
    assert_eq!(builds.get(), 1);
    let terminal = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Kind::Terminal)
        .map(|(_, n)| n)
        .expect("terminal node");
    assert_eq!(terminal.label(), Some("Shell"));
    assert!(terminal.text_selection().is_some());
    assert_eq!(terminal.children().len(), 2);
    let runs: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Kind::TextRun)
        .map(|(_, n)| n)
        .collect();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].value(), Some("$ ls"));
    assert_eq!(runs[1].value(), Some("ok"));

    // Verify character positions and widths scale with frame.scale alongside bounds.
    let mut scaled_nodes = Vec::new();
    let mut scaled_listed = Vec::new();
    let mut scaled_toggle = None;
    let scaled_frame = crate::input::Frame {
        x: 0.0,
        y: 0.0,
        scale: 2.0,
        top: None,
    };
    let within = Within {
        frame: scaled_frame,
        ..Within::SURFACE
    };
    super::walk(
        &root,
        within,
        &mut scaled_toggle,
        &mut scaled_nodes,
        &mut scaled_listed,
    );
    let scaled_run = scaled_nodes
        .iter()
        .find_map(|(_, n)| (n.role() == Kind::TextRun && n.value() == Some("$ ls")).then_some(n))
        .expect("scaled run");
    assert_eq!(
        scaled_run.character_positions(),
        Some(&[0.0, 20.0, 40.0, 60.0][..])
    );
    assert_eq!(scaled_run.character_widths(), Some(&[20.0; 4][..]));
}

fn pressable_access_id(node: &Node<Told>) -> Option<accesskit::NodeId> {
    if node.handlers.pressable() {
        return super::access_id(node, 0);
    }
    node.children.iter().find_map(pressable_access_id)
}

#[test]
fn disabled_leaving_and_hidden_ancestors_block_access_actions() {
    use crate::button;

    let click = |target| ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    };

    let disabled: View<Told> = crate::column![button("Go").on_press(Told::Opened)]
        .enabled(false)
        .into();
    let (mut disabled_root, disabled_nodes) = described(disabled.styled_in(&style()));
    let buttons = with(&disabled_nodes, Kind::Button);
    assert_eq!(buttons.len(), 1);
    assert!(buttons[0].is_disabled());
    assert!(!buttons[0].supports_action(Action::Click));
    assert_eq!(
        asked(&mut disabled_root, Kind::Button, Action::Click, None),
        None
    );

    let active: View<Told> = crate::column![button("Go").on_press(Told::Opened)].into();
    let (mut leaving_root, _) = described(active.styled_in(&style()));
    let leaving_target = pressable_access_id(&leaving_root).expect("active button id");
    assert!(act(&mut leaving_root, &click(leaving_target)).is_some());
    leaving_root.leaving = Some(1);
    assert!(act(&mut leaving_root, &click(leaving_target)).is_none());
    assert!(super::view_of(&leaving_root, leaving_target).is_none());

    let hidden: View<Told> = crate::column![button("Go").on_press(Told::Opened)]
        .hidden_from_access()
        .into();
    let (mut hidden_root, hidden_nodes) = described(hidden.styled_in(&style()));
    assert_eq!(with(&hidden_nodes, Kind::Button), [] as [&Described; 0]);
    let hidden_target = pressable_access_id(&hidden_root).expect("hidden button id");
    assert!(act(&mut hidden_root, &click(hidden_target)).is_none());
    assert!(super::view_of(&hidden_root, hidden_target).is_none());
}

#[test]
fn read_only_entry_omits_and_rejects_set_value() {
    let locked = entry::<Told>("fixed")
        .read_only()
        .on_input(|_| Told::Opened);
    let (mut locked_root, locked_nodes) = described(locked);
    let inputs = with(&locked_nodes, Kind::TextInput);
    assert_eq!(inputs.len(), 1);
    assert!(!inputs[0].supports_action(Action::SetValue));
    assert!(inputs[0].supports_action(Action::Focus));
    assert_eq!(
        asked(
            &mut locked_root,
            Kind::TextInput,
            Action::SetValue,
            Some(ActionData::Value("changed".into())),
        ),
        None
    );

    let multiline = entry::<Told>("lines")
        .multiline()
        .read_only()
        .on_input(|_| Told::Opened);
    let (mut multiline_root, multiline_nodes) = described(multiline);
    let areas = with(&multiline_nodes, Kind::TextInput);
    assert_eq!(areas.len(), 1);
    assert!(!areas[0].supports_action(Action::SetValue));
    assert_eq!(
        asked(
            &mut multiline_root,
            Kind::TextInput,
            Action::SetValue,
            Some(ActionData::Value("changed".into())),
        ),
        None
    );

    let editable = entry::<Told>("edit").on_input(|_| Told::Opened);
    let (mut editable_root, editable_nodes) = described(editable);
    let inputs = with(&editable_nodes, Kind::TextInput);
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].supports_action(Action::SetValue));
    assert_eq!(
        asked(
            &mut editable_root,
            Kind::TextInput,
            Action::SetValue,
            Some(ActionData::Value("changed".into())),
        ),
        Some(Told::Opened)
    );
}

#[test]
fn popover_collapse_closes_open_popover_and_expand_is_idempotent() {
    let choices = vec!["Left".to_owned(), "Right".to_owned()];
    let row = View::from(combo_row("Hand", &choices, 1, Told::Picked).on_open(Told::Opened))
        .styled_in(&style());
    let (mut root, _) = described(row);
    let target_of = |root: &Node<Told>| {
        let update = tree(root, (Role::Window, ""), None, &[]);
        update
            .nodes
            .into_iter()
            .find(|(_, node)| node.role() == Kind::ComboBox)
            .expect("combo box node")
    };
    let req = |target, action| ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    };

    let (target, _) = target_of(&root);
    assert!(
        act(&mut root, &req(target, Action::Collapse)).is_none(),
        "collapsing a closed popover must be a no-op"
    );

    let Some(Asked::Open(row_id, told)) = act(&mut root, &req(target, Action::Expand)) else {
        panic!("expanding a closed popover must open it");
    };
    assert_eq!(told, Some(Told::Opened));
    assert!(root.open_popover(row_id, false));
    assert!(root.popover_open_within());

    let (target, node) = target_of(&root);
    assert_eq!(node.is_expanded(), Some(true));
    assert!(
        act(&mut root, &req(target, Action::Expand)).is_none(),
        "expanding an already open popover must not re-fire on_open"
    );

    let Some(Asked::PickedRan(anchor)) = act(&mut root, &req(target, Action::Collapse)) else {
        panic!("collapsing an open popover must close it without re-firing on_open");
    };
    let mut dismissed = Vec::new();
    assert!(root.close_popover_at(anchor, &mut dismissed));
    assert!(!root.popover_open_within());
    assert_eq!(target_of(&root).1.is_expanded(), Some(false));
}

#[test]
fn expander_row_expand_and_collapse_are_idempotent() {
    use crate::rows::expander_row;

    let req = |target, action| ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    };
    let header_of = |root: &Node<Told>| {
        let update = tree(root, (Role::Window, ""), None, &[]);
        update
            .nodes
            .into_iter()
            .find(|(_, node)| node.label() == Some("Proxy"))
            .expect("expander header")
    };

    let uncontrolled = View::from(expander_row("Proxy", [list_row("Host")])).styled_in(&style());
    let (mut root, _) = described(uncontrolled);
    let (target, node) = header_of(&root);
    assert_eq!(node.is_expanded(), Some(false));
    assert!(act(&mut root, &req(target, Action::Collapse)).is_none());

    let Some(Asked::ToggleExpand(id)) = act(&mut root, &req(target, Action::Expand)) else {
        panic!("expanding a collapsed expander row must toggle it");
    };
    assert!(root.toggle_expand(id));
    let (target, node) = header_of(&root);
    assert_eq!(node.is_expanded(), Some(true));
    assert!(act(&mut root, &req(target, Action::Expand)).is_none());

    let Some(Asked::ToggleExpand(id)) = act(&mut root, &req(target, Action::Collapse)) else {
        panic!("collapsing an expanded expander row must toggle it");
    };
    assert!(root.toggle_expand(id));
    assert_eq!(header_of(&root).1.is_expanded(), Some(false));

    let open_ctrl =
        View::from(expander_row("Proxy", [list_row("Host")]).on_expand(true, Told::Flipped))
            .styled_in(&style());
    let (mut open_root, _) = described(open_ctrl);
    let (open_target, _) = header_of(&open_root);
    assert!(act(&mut open_root, &req(open_target, Action::Expand)).is_none());
    assert!(matches!(
        act(&mut open_root, &req(open_target, Action::Collapse)),
        Some(Asked::Told(ref msgs)) if msgs == &[Told::Flipped]
    ));

    let closed_ctrl =
        View::from(expander_row("Proxy", [list_row("Host")]).on_expand(false, Told::Flipped))
            .styled_in(&style());
    let (mut closed_root, _) = described(closed_ctrl);
    let (closed_target, _) = header_of(&closed_root);
    assert!(act(&mut closed_root, &req(closed_target, Action::Collapse)).is_none());
    assert!(matches!(
        act(&mut closed_root, &req(closed_target, Action::Expand)),
        Some(Asked::Told(ref msgs)) if msgs == &[Told::Flipped]
    ));
}

#[test]
fn live_frame_sink_is_exposed_as_image_only_when_named() {
    let sink = crate::image::FrameSink::headless();
    let (_, unnamed_nodes) = described(crate::frame_sink(&sink).min_size(160.0, 90.0));
    assert_eq!(with(&unnamed_nodes, Kind::Image), [] as [&Described; 0]);

    let (_, named_nodes) = described(
        crate::frame_sink_contain(&sink)
            .min_size(160.0, 90.0)
            .accessible_name("Camera preview"),
    );
    let images = with(&named_nodes, Kind::Image);
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].label(), Some("Camera preview"));
}

#[test]
fn non_finite_numeric_action_and_value_bounds_do_not_forward_nan_or_panic() {
    let slider = crate::slider(0.5, |value, _| Told::Picked((value * 100.0) as usize))
        .accessible_name("Volume")
        .styled_in(&style());
    let (mut root, _) = described(slider);
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            asked(
                &mut root,
                Kind::Slider,
                Action::SetValue,
                Some(ActionData::NumericValue(invalid)),
            ),
            None,
            "non-finite NumericValue({invalid}) must be rejected"
        );
    }

    let value = super::Value {
        now: 0.5,
        lower: f64::NAN,
        upper: f64::NAN,
        step: 0.1,
        set: std::rc::Rc::new(|v| v),
    };
    let clamped = value.set(f64::NAN);
    assert!(
        clamped.is_finite(),
        "Value::set must return finite value even with NaN bounds/input, got {clamped}"
    );
}

#[test]
fn terminal_runs_validate_character_index_and_preserve_popup_space_bits() {
    let handle = super::AccessHandle::new();
    let view = crate::empty::<Told>()
        .min_size(120.0, 40.0)
        .accessible_terminal(handle, move || super::AccessibleTerminal {
            name: Some("Shell".to_owned()),
            runs: vec![super::AccessibleTextRun {
                text: "hi".to_owned(),
                bounds: [0.0, 0.0, 20.0, 16.0],
                character_lengths: vec![1, 1],
                character_positions: vec![0.0, 10.0],
                character_widths: vec![10.0, 10.0],
            }],
            selection: Some((
                super::AccessibleTextPosition {
                    run_index: 0,
                    character_index: 0,
                },
                super::AccessibleTextPosition {
                    run_index: 0,
                    character_index: 99,
                },
            )),
        });
    let root = drawn(view.styled_in(&style()), 120.0, 40.0);
    let update = tree(&root, (Role::Window, ""), None, &[]);
    let terminal = update
        .nodes
        .iter()
        .find_map(|(_, n)| (n.role() == Kind::Terminal).then_some(n))
        .expect("terminal node");
    assert_eq!(
        terminal.text_selection(),
        None,
        "out-of-range character_index must not produce a TextSelection"
    );

    let walk_in_space = |space: u32| {
        let mut nodes = Vec::new();
        let mut listed = Vec::new();
        let mut toggle = None;
        let within = Within {
            space,
            ..Within::SURFACE
        };
        super::walk(&root, within, &mut toggle, &mut nodes, &mut listed);
        nodes
            .into_iter()
            .find_map(|(id, n)| (n.role() == Kind::TextRun).then_some(id))
            .expect("text run id")
    };
    let run_a = walk_in_space(0x0010_0001);
    let run_b = walk_in_space(0x0020_0001);
    assert_ne!(
        run_a, run_b,
        "terminal run AccessIds must stay distinct when upper popup space bits differ"
    );
}
