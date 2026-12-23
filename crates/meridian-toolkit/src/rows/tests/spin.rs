use super::super::SPIN_BUTTON;
use super::super::Steps;
use super::super::spin_row;
use super::click_point;
use super::keyed;
use crate::draw::drawn;
use crate::input::keyed_center;
use crate::tree::Node;
use crate::view::Key;

#[test]
fn a_spin_rows_buttons_are_round_in_a_row_of_two_lines() {
    let row = spin_row(
        "Room Between Tiled Windows",
        8.0,
        Steps::new(0.0, 48.0, 1.0),
        |_| (),
    )
    .subtitle("In pixels");
    let node = drawn(row, 600.0, 200.0);
    for name in ["list-remove-symbolic", "list-add-symbolic"] {
        let button = keyed(&node, Key::of(name)).expect(name);
        assert_eq!(
            (button.place.width, button.place.height),
            (SPIN_BUTTON, SPIN_BUTTON),
            "{name}"
        );
    }
}

#[test]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "whole numbers")]
fn steps_keep_a_value_within_them_or_bring_it_round() {
    let hours = Steps::new(0.0, 23.0, 1.0);
    assert_eq!(hours.within(24.0), 23.0);
    assert_eq!(hours.within(-1.0), 0.0);
    assert!(!hours.can_raise(23.0));
    let round = hours.wrapping();
    assert_eq!(round.within(24.0), 0.0);
    assert_eq!(round.within(-1.0), 23.0);
    assert!(round.can_raise(23.0) && round.can_lower(0.0));
}

#[test]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "exact boundary values")]
fn steps_within_handles_inverted_and_nan_bounds() {
    let inverted = Steps::new(10.0, 2.0, 1.0);
    assert_eq!(inverted.within(0.0), 2.0);
    assert_eq!(inverted.within(5.0), 5.0);
    assert_eq!(inverted.within(20.0), 10.0);

    let wrapped = inverted.wrapping();
    assert_eq!(wrapped.within(11.0), 2.0);
    assert_eq!(wrapped.within(1.0), 10.0);

    assert_eq!(Steps::new(2.0, 10.0, 1.0).within(f64::NAN), 2.0);
    assert_eq!(Steps::new(f64::NAN, 10.0, 1.0).within(5.0), 5.0);
    assert_eq!(Steps::new(f64::NAN, 10.0, 1.0).within(-3.0), 0.0);
    assert_eq!(Steps::new(4.0, f64::NAN, 1.0).within(9.0), 4.0);
    assert_eq!(Steps::new(f64::NAN, f64::NAN, 1.0).within(f64::NAN), 0.0);
}

fn spin_submit(
    focus: &mut crate::focus::Focus,
    node: &mut Node<f64>,
    text: &str,
    blur: bool,
) -> Vec<f64> {
    let mut typesetter = meridian_text::Typesetter::default();
    let mut send = |keysym: crate::Keysym, modifiers: crate::Modifiers, chars: &str| {
        let mut told = Vec::new();
        focus.key(
            node,
            &crate::Keystroke {
                keysym,
                plain: keysym,
                latin_keysym: Some(keysym),
                keycode: 0,
                pressed: true,
                repeat: false,
                modifiers,
                text: chars.to_owned(),
            },
            &mut typesetter,
            &mut told,
        );
        told
    };
    let ctrl = crate::Modifiers {
        control: true,
        ..crate::Modifiers::default()
    };
    send(crate::Keysym::a, ctrl, "");
    for ch in text.chars() {
        let sym = crate::Keysym::new(u32::from(ch));
        send(sym, crate::Modifiers::default(), &ch.to_string());
    }
    let finish = if blur {
        crate::Keysym::Tab
    } else {
        crate::Keysym::Return
    };
    send(finish, crate::Modifiers::default(), "")
}

#[test]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "exact finite values")]
fn spin_controls_reject_non_finite_input_and_guard_steps_within() {
    let steps = Steps::new(1.0, 10.0, 1.0);
    assert_eq!(steps.within(f64::NAN), 1.0);
    assert_eq!(steps.within(f64::INFINITY), 10.0);
    assert_eq!(steps.within(f64::NEG_INFINITY), 1.0);
    let wrapped = steps.wrapping();
    assert_eq!(wrapped.within(f64::NAN), 1.0);
    assert_eq!(wrapped.within(f64::INFINITY), 1.0);
    assert_eq!(wrapped.within(f64::NEG_INFINITY), 10.0);

    for view in [
        crate::View::from(spin_row("Count", 5.0, steps, |n| n)),
        crate::View::from(super::super::spin_button(5.0, steps, |n| n)),
    ] {
        let mut node = drawn(view, 400.0, 80.0);
        let mut focus = crate::focus::Focus::default();
        let mut typesetter = meridian_text::Typesetter::default();
        focus.keyboard(true);
        focus.key(
            &mut node,
            &crate::Keystroke {
                keysym: crate::Keysym::Tab,
                plain: crate::Keysym::Tab,
                latin_keysym: Some(crate::Keysym::Tab),
                keycode: 0,
                pressed: true,
                repeat: false,
                modifiers: crate::Modifiers::default(),
                text: String::new(),
            },
            &mut typesetter,
            &mut Vec::new(),
        );
        for bad in ["NaN", "nan", "inf", "-inf", "Infinity"] {
            let got = spin_submit(&mut focus, &mut node, bad, false);
            assert!(got.is_empty(), "{bad} must be rejected, got {got:?}");
        }
        assert_eq!(spin_submit(&mut focus, &mut node, "8", false), [8.0]);
        let blurred = spin_submit(&mut focus, &mut node, "NaN", true);
        assert!(
            blurred.is_empty(),
            "blurring NaN must be rejected, got {blurred:?}"
        );
    }
}

#[test]
fn spin_button_disabled_step_buttons_do_not_double_dim() {
    let at_min = drawn(
        super::super::spin_button(0.0, Steps::new(0.0, 10.0, 1.0), |_| ()),
        200.0,
        60.0,
    );
    let less = keyed(&at_min, Key::of("list-remove-symbolic")).expect("decrement button");
    let more = keyed(&at_min, Key::of("list-add-symbolic")).expect("increment button");
    assert!(less.handlers.insensitive());
    assert_eq!(less.look.opacity, 1.0);
    assert!(!more.handlers.insensitive());

    let at_max = drawn(
        super::super::spin_button(10.0, Steps::new(0.0, 10.0, 1.0), |_| ()),
        200.0,
        60.0,
    );
    let less = keyed(&at_max, Key::of("list-remove-symbolic")).expect("decrement button");
    let more = keyed(&at_max, Key::of("list-add-symbolic")).expect("increment button");
    assert!(!less.handlers.insensitive());
    assert!(more.handlers.insensitive());
    assert_eq!(more.look.opacity, 1.0);
}

#[test]
fn spin_button_step_commits_uncommitted_text_and_keeps_popover() {
    let steps = Steps::new(0.0, 10.0, 1.0);
    let mut root = drawn(super::super::spin_button(3.0, steps, |n| n), 240.0, 60.0);
    let field_id = keyed(&root, Key::of("field"))
        .and_then(crate::input::id_of)
        .expect("spin field id");
    let field_pt = keyed_center(&root, crate::input::Frame::SURFACE, Key::of("field"))
        .expect("spin field center");
    let plus_pt = keyed_center(
        &root,
        crate::input::Frame::SURFACE,
        Key::of("list-add-symbolic"),
    )
    .expect("spin plus center");

    let mut focus = crate::focus::Focus::default();
    let mut fingers = crate::input::Fingers::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);
    let mut told = Vec::new();
    click_point(
        &mut root,
        &mut focus,
        &mut fingers,
        &mut typesetter,
        field_pt,
        &mut told,
    );
    assert_eq!(focus.focused(), Some(field_id));

    let key = |keysym, text: &str| crate::Keystroke {
        keysym,
        plain: keysym,
        latin_keysym: Some(keysym),
        keycode: 0,
        pressed: true,
        repeat: false,
        modifiers: crate::Modifiers::default(),
        text: text.to_owned(),
    };
    focus.key(
        &mut root,
        &key(crate::Keysym::BackSpace, ""),
        &mut typesetter,
        &mut told,
    );
    focus.key(
        &mut root,
        &key(crate::Keysym::_7, "7"),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(told, [] as [f64; 0]);

    click_point(
        &mut root,
        &mut focus,
        &mut fingers,
        &mut typesetter,
        plus_pt,
        &mut told,
    );
    assert_eq!(
        told,
        vec![8.0],
        "stepping + after typing 7 must step from typed 7 to 8 instead of stale 3 to 4"
    );
    assert_eq!(focus.focused(), Some(field_id));
    assert!(
        !fingers.pressed.picked,
        "SpinButton step buttons must keep popovers open"
    );
}

fn relayout_spin(
    node: &mut Node<f64>,
    value: f64,
    steps: Steps,
    focus: &mut crate::focus::Focus,
    typesetter: &mut meridian_text::Typesetter,
    ids: &mut crate::draw::Ids,
    told: &mut Vec<f64>,
) {
    node.update(
        super::super::spin_button(value, steps, |n| n).into(),
        &mut Vec::new(),
    );
    focus.allocate(
        node,
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 60.0,
        },
        typesetter,
    );
    crate::draw::unseen(node, typesetter, ids);
    focus.tell(node, told);
}

#[test]
fn spin_button_keeps_focus_at_upper_bound_for_pointer() {
    let steps = Steps::new(0.0, 10.0, 1.0);
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut at_nine = drawn(super::super::spin_button(9.0, steps, |n| n), 240.0, 60.0);
    let field_id = keyed(&at_nine, Key::of("field"))
        .and_then(crate::input::id_of)
        .expect("field id");
    let field_pt = keyed_center(&at_nine, crate::input::Frame::SURFACE, Key::of("field"))
        .expect("field center");
    let plus_pt = keyed_center(
        &at_nine,
        crate::input::Frame::SURFACE,
        Key::of("list-add-symbolic"),
    )
    .expect("plus center");
    let mut focus = crate::focus::Focus::default();
    let mut fingers = crate::input::Fingers::default();
    focus.keyboard(true);
    let mut told = Vec::new();
    click_point(
        &mut at_nine,
        &mut focus,
        &mut fingers,
        &mut typesetter,
        field_pt,
        &mut told,
    );
    click_point(
        &mut at_nine,
        &mut focus,
        &mut fingers,
        &mut typesetter,
        plus_pt,
        &mut told,
    );
    assert_eq!(told, vec![10.0]);
    relayout_spin(
        &mut at_nine,
        10.0,
        steps,
        &mut focus,
        &mut typesetter,
        &mut ids,
        &mut told,
    );
    assert_eq!(focus.focused(), Some(field_id));
}

#[test]
fn spin_button_keeps_focus_at_upper_bound_for_keyboard() {
    let steps = Steps::new(0.0, 10.0, 1.0);
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut kb_nine = drawn(super::super::spin_button(9.0, steps, |n| n), 240.0, 60.0);
    let field_id = keyed(&kb_nine, Key::of("field"))
        .and_then(crate::input::id_of)
        .expect("kb field id");
    let mut focus = crate::focus::Focus::default();
    focus.keyboard(true);
    let mut told = Vec::new();
    let key = |keysym, pressed| crate::Keystroke {
        keysym,
        plain: keysym,
        latin_keysym: Some(keysym),
        keycode: 0,
        pressed,
        repeat: false,
        modifiers: crate::Modifiers::default(),
        text: String::new(),
    };
    for _ in 0..3 {
        focus.key(
            &mut kb_nine,
            &key(crate::Keysym::Tab, true),
            &mut typesetter,
            &mut told,
        );
    }
    focus.key(
        &mut kb_nine,
        &key(crate::Keysym::space, true),
        &mut typesetter,
        &mut told,
    );
    focus.key(
        &mut kb_nine,
        &key(crate::Keysym::space, false),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(told, vec![10.0]);
    relayout_spin(
        &mut kb_nine,
        10.0,
        steps,
        &mut focus,
        &mut typesetter,
        &mut ids,
        &mut told,
    );
    assert_eq!(focus.focused(), Some(field_id));
}

#[test]
fn spin_button_access_click_resets_clamped_out_of_range_text() {
    use accesskit::{Action, ActionRequest, Role as AccessRole, TreeId};

    let steps = Steps::new(0.0, 10.0, 1.0);
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut root = drawn(super::super::spin_button(9.0, steps, |n| n), 240.0, 60.0);
    let field_pt = keyed_center(&root, crate::input::Frame::SURFACE, Key::of("field"))
        .expect("spin field center");

    let mut focus = crate::focus::Focus::default();
    let mut fingers = crate::input::Fingers::default();
    focus.keyboard(true);
    let mut told = Vec::new();
    click_point(
        &mut root,
        &mut focus,
        &mut fingers,
        &mut typesetter,
        field_pt,
        &mut told,
    );

    let key = |keysym, text: &str| crate::Keystroke {
        keysym,
        plain: keysym,
        latin_keysym: Some(keysym),
        keycode: 0,
        pressed: true,
        repeat: false,
        modifiers: crate::Modifiers::default(),
        text: text.to_owned(),
    };
    focus.key(
        &mut root,
        &key(crate::Keysym::BackSpace, ""),
        &mut typesetter,
        &mut told,
    );
    focus.key(
        &mut root,
        &key(crate::Keysym::_9, "9"),
        &mut typesetter,
        &mut told,
    );
    focus.key(
        &mut root,
        &key(crate::Keysym::_9, "9"),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(told, [] as [f64; 0]);

    let update = crate::access::tree(&root, (crate::Role::Window, ""), None, &[]);
    let decrease_label = crate::i18n::tr!("decrease");
    let decrease = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == AccessRole::Button && node.label() == Some(decrease_label.as_str())
        })
        .map(|(id, _)| *id)
        .expect("decrease button access node");
    let request = ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: decrease,
        data: None,
    };
    let Some(crate::access::Asked::Told(messages)) = crate::access::act(&mut root, &request) else {
        panic!("AT-SPI click on Decrease must produce stepped value");
    };
    assert_eq!(messages, vec![9.0]);

    relayout_spin(
        &mut root,
        9.0,
        steps,
        &mut focus,
        &mut typesetter,
        &mut ids,
        &mut told,
    );
    let field = keyed(&root, Key::of("field")).expect("spin field");
    let crate::tree::Shown::Entry(field) = &field.shown else {
        panic!("spin field is not an entry");
    };
    assert_eq!(
        field.text.as_str(),
        "9",
        "AT-SPI step clamping back to the current value must reset uncommitted field text"
    );
}
