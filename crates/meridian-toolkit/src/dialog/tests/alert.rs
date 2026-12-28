use meridian_style::{Choices, Style};

use super::{framed_place, keyed, laid_out_root, send_alert_key};
use crate::view::View;

#[test]
fn alert_escape_triggers_plain_cancel_answer() {
    let send_escape = |view: View<u8>| send_alert_key(view, crate::Keysym::Escape, 9);

    let default_cancel = super::super::alert("Delete?")
        .answer("Cancel", super::super::Answer::Plain, 1)
        .answer("Delete", super::super::Answer::Destructive, 2)
        .into();
    assert_eq!(send_escape(default_cancel), [1]);

    let custom = super::super::alert("Confirm")
        .answer("Delete", super::super::Answer::Destructive, 2)
        .escape(9)
        .into();
    assert_eq!(send_escape(custom), [9]);

    let destructive_only = super::super::alert("Erase")
        .answer("Erase", super::super::Answer::Destructive, 2)
        .into();
    assert!(
        send_escape(destructive_only).is_empty(),
        "Escape must not fire a destructive answer"
    );
}

#[test]
fn alert_skips_auto_focus_on_destructive_answers() {
    let send_return = |view: View<u8>| send_alert_key(view, crate::Keysym::Return, 36);

    let destructive_first = super::super::alert("Discard changes?")
        .answer("Discard", super::super::Answer::Destructive, 1)
        .answer("Keep Editing", super::super::Answer::Plain, 2)
        .into();
    assert_eq!(
        send_return(destructive_first),
        [2],
        "auto-focus must skip destructive index 0 and focus the non-destructive answer"
    );

    let plain_first = super::super::alert("Delete?")
        .answer("Cancel", super::super::Answer::Plain, 1)
        .answer("Delete", super::super::Answer::Destructive, 2)
        .into();
    assert_eq!(send_return(plain_first), [1]);

    let destructive_only = super::super::alert("Erase?")
        .answer("Erase", super::super::Answer::Destructive, 1)
        .into();
    assert!(
        send_return(destructive_only).is_empty(),
        "auto-focus must not arm a sole destructive answer"
    );
}

#[test]
fn bottom_alert_answers_scale_proportionally_and_stay_squircles_at_largest() {
    let answer_radius = |corner_scale, simple_corners| {
        let style = Style::new(Choices {
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        let view: View<u8> = super::super::alert("Delete?")
            .answer("Cancel", super::super::Answer::Plain, 1)
            .into();
        let node = crate::draw::drawn(view.styled_in(&style), 360.0, 600.0);
        let answer =
            keyed(&node, crate::view::Key::of(("answer", 0usize))).expect("bottom answer button");
        answer
            .look
            .drawn_radii(answer.place.width, answer.place.height)[0]
    };

    assert!(
        (answer_radius(1.0, false) - meridian_style::control_radius(super::super::BOTTOM_ANSWER))
            .abs()
            < 1e-4
    );
    assert!(
        (answer_radius(2.0, false)
            - (super::super::BOTTOM_ANSWER / 2.0) / meridian_style::CONTINUOUS)
            .abs()
            < 1e-4
    );
    assert!((answer_radius(2.0, true) - super::super::BOTTOM_ANSWER / 2.0).abs() < 1e-4);
}

#[test]
fn alert_answer_enabled_toggles_disabled_state_and_autofocus() {
    let dialog = super::super::alert("Confirm")
        .answer("Save", super::super::Answer::Suggested, 1)
        .answer("Cancel", super::super::Answer::Plain, 0)
        .answer_enabled(0, false);
    assert_eq!(dialog.disabled, vec![0]);

    let mut disabled_view: crate::View<i32> = super::super::alert_answer_button(
        0,
        ("Save".to_owned(), super::super::Answer::Suggested, 1),
        false,
        false,
        true,
    )
    .into();
    assert!(disabled_view.handlers_mut().insensitive);
    assert!(!disabled_view.handlers_mut().take_focus);

    let mut enabled_view: crate::View<i32> = super::super::alert_answer_button(
        0,
        ("Save".to_owned(), super::super::Answer::Suggested, 1),
        false,
        true,
        true,
    )
    .into();
    assert!(!enabled_view.handlers_mut().insensitive);
    assert!(enabled_view.handlers_mut().take_focus);

    let reenabled = dialog.answer_enabled(0, true);
    assert_eq!(reenabled.disabled, [] as [usize; 0]);
}

#[test]
fn narrow_alert_dialog_and_form_dialog_scroll_content_and_stack_form_buttons() {
    use crate::{WidgetLayout, tree::Shown, view::empty};

    let style = Style::new(Choices::default());

    // 1. Short narrow Alert scrolls its message area and keeps answers unclipped inside sheet.
    let long_body = "Line of detailed alert explanation text. ".repeat(30);
    let alert_view: View<u8> = super::super::alert("Confirm Action")
        .body(long_body)
        .answer("Cancel", super::super::Answer::Plain, 0)
        .answer("Proceed", super::super::Answer::Suggested, 1)
        .into();
    let alert_root = laid_out_root(alert_view, &style, 360.0, 260.0);
    let alert_sheet = &alert_root.children[1];
    let alert_msg = keyed(alert_sheet, crate::view::Key::of("message")).expect("alert message");
    let Shown::Scroll(alert_scroll) = &alert_msg.shown else {
        panic!("alert message area must scroll when constrained");
    };
    assert!(
        alert_scroll.most > 0.0,
        "long alert message must overflow into scroll"
    );
    let (_, ans_y, _, ans_h) = framed_place(alert_sheet, crate::view::Key::of("answers"));
    assert!(
        ans_y + ans_h <= alert_sheet.place.y + alert_sheet.place.height + 0.5,
        "alert answers ({ans_y}..{}) must stay inside sheet ({}..{})",
        ans_y + ans_h,
        alert_sheet.place.y,
        alert_sheet.place.y + alert_sheet.place.height
    );

    // 2. Dialog without max_height scrolls tall content when viewport shrinks (e.g. docked OSK).
    let dlg_view: View<()> = super::super::dialog("Info", (), empty().min_size(0.0, 500.0)).into();
    let dlg_root = laid_out_root(dlg_view, &style, 360.0, 240.0);
    let dlg_sheet = &dlg_root.children[1];
    let dlg_scroll = crate::draw::find_scroll(dlg_sheet).expect("fallback dialog scroll");
    assert!(dlg_scroll.most > 0.0);
    assert!(dlg_sheet.place.height <= 240.0);

    // 3. Narrow short FormDialog without max_height scrolls content AND stacks full-width buttons.
    let form_view: View<u8> = super::super::form_dialog("Edit Item", empty().min_size(0.0, 500.0))
        .cancel("Cancel", 0)
        .confirm("Save", Some(1))
        .into();
    let form_narrow = laid_out_root(form_view, &style, 360.0, 280.0);
    let form_sheet = &form_narrow.children[1];
    let form_scroll = crate::draw::find_scroll(form_sheet).expect("fallback form scroll");
    assert!(form_scroll.most > 0.0);
    let (_, cancel_y, cancel_w, cancel_h) =
        framed_place(form_sheet, crate::view::Key::of("cancel"));
    let (_, confirm_y, confirm_w, confirm_h) =
        framed_place(form_sheet, crate::view::Key::of("confirm"));
    assert!(
        confirm_y >= cancel_y + cancel_h - 0.5,
        "narrow FormDialog buttons must stack vertically: cancel_y={cancel_y} h={cancel_h} confirm_y={confirm_y}"
    );
    assert!(
        (cancel_h - super::super::BOTTOM_ANSWER).abs() < 0.5
            && (confirm_h - super::super::BOTTOM_ANSWER).abs() < 0.5
            && (cancel_w - confirm_w).abs() < 0.5,
        "stacked FormDialog buttons must use full-width bottom answer sizing"
    );
    assert!(
        confirm_y + confirm_h <= form_sheet.place.y + form_sheet.place.height + 0.5,
        "stacked FormDialog buttons must not clip below sheet"
    );

    // 4. Wide FormDialog keeps Cancel and Confirm side by side.
    let form_wide_view: View<u8> =
        super::super::form_dialog("Edit Item", empty().min_size(0.0, 120.0))
            .cancel("Cancel", 0)
            .confirm("Save", Some(1))
            .into();
    let form_wide = laid_out_root(form_wide_view, &style, 700.0, 600.0);
    let wide_sheet = &form_wide.children[1];
    let (wx1, wy1, _, _) = framed_place(wide_sheet, crate::view::Key::of("cancel"));
    let (wx2, wy2, _, _) = framed_place(wide_sheet, crate::view::Key::of("confirm"));
    assert!(
        (wy1 - wy2).abs() < 1.0 && wx2 > wx1,
        "wide FormDialog buttons must sit side by side: cancel=({wx1},{wy1}) confirm=({wx2},{wy2})"
    );
}

fn shown_keyed<M>(
    node: &crate::tree::Node<M>,
    target: crate::view::Key,
) -> Option<&crate::tree::Node<M>> {
    if node.key == Some(target) {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| shown_keyed(child, target))
}

#[test]
fn alert_and_form_buttons_use_app_glass_while_banner_action_stays_non_nested() {
    use crate::view::Key;
    use meridian_canvas::Contrast;
    use meridian_style::{Choices, Scheme, Style};

    for scheme in [Scheme::Light, Scheme::Dark] {
        let app_on = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });

        let alert_view: View<u8> = super::super::alert("Delete?")
            .answer("Cancel", super::super::Answer::Plain, 0)
            .answer("Delete", super::super::Answer::Destructive, 1)
            .no_scrim()
            .into();
        let alert_root = crate::draw::drawn_in_style(alert_view, &app_on, 600.0, 400.0);
        assert!(alert_root.look.glass.is_none(), "alert sheet stays solid");
        let cancel = shown_keyed(&alert_root, Key::of(("answer", 0_usize))).expect("cancel");
        let delete = shown_keyed(&alert_root, Key::of(("answer", 1_usize))).expect("delete");
        assert!(cancel.look.glass.is_some());
        let del_glass = delete.look.glass.expect("destructive alert glass");
        assert_eq!(del_glass.contrast, Contrast::Dark);
        assert_eq!(
            delete.look.fill,
            Some(app_on.app_glass_destructive().fill.into())
        );

        let form_view: View<u8> = super::super::form_dialog("Rename", crate::empty())
            .cancel("Cancel", 0)
            .confirm("Save", Some(1))
            .no_scrim()
            .into();
        let form_root = crate::draw::drawn_in_style(form_view, &app_on, 600.0, 500.0);
        assert!(form_root.look.glass.is_none(), "form sheet stays solid");
        let confirm = shown_keyed(&form_root, Key::of("confirm")).expect("confirm");
        let confirm_glass = confirm.look.glass.expect("suggested form glass");
        assert_eq!(confirm_glass.contrast, Contrast::Dark);
        assert_eq!(
            confirm.look.fill,
            Some(app_on.app_glass_suggested().fill.into())
        );

        let banner_view = View::from(super::super::banner("Offline").action("Retry", ()));
        let banner_root = crate::draw::drawn_in_style(banner_view, &app_on, 500.0, 120.0);
        assert!(banner_root.look.glass.is_some());
        let action = shown_keyed(&banner_root, Key::of("action")).expect("banner action");
        assert!(
            action.look.glass.is_none(),
            "banner action button must not nest glass inside banner"
        );
    }
}

fn assert_scheme_plain_ink<M>(
    root: &crate::tree::Node<M>,
    key: crate::view::Key,
    scheme_style: &Style,
    label: &str,
) {
    let button = shown_keyed(root, key).expect(label);
    let expected_ink = scheme_style
        .app_glass_surface(meridian_style::Tier::Bar)
        .foreground;
    let Some(crate::view::Paint::Color(fg)) = button.look.foreground else {
        panic!(
            "{label}: expected resolved foreground color, got {:?}",
            button.look.foreground
        );
    };
    assert_eq!(
        fg, expected_ink,
        "{label}: foreground must follow dialog scheme"
    );
    let ratio = meridian_style::contrast_ratio(fg, scheme_style.dialog.background);
    assert!(
        ratio >= 4.5,
        "{label}: contrast {ratio:.2} against opaque dialog surface must be >= 4.5"
    );
}

fn assert_dialogs_follow_scheme_ink(
    base: &Style,
    flipped: &Style,
    (width, height): (f32, f32),
    layout_name: &str,
) {
    use crate::{Widget, WidgetLayout, button::button, view::Key};

    let scheme = base.scheme;
    let alert_view: View<u8> = super::super::alert("Unsaved Edits")
        .body("You have unsaved edits.")
        .content(button("Secondary").floating().expand_width().key("extra"))
        .answer("Save a Copy", super::super::Answer::Suggested, 1)
        .answer("Discard", super::super::Answer::Destructive, 2)
        .answer("Keep Editing", super::super::Answer::Plain, 0)
        .into();
    let alert_root = crate::draw::drawn_in_style(alert_view, flipped, width, height);
    assert_scheme_plain_ink(
        &alert_root,
        Key::of(("answer", 2_usize)),
        base,
        &format!("{scheme:?} {layout_name} Alert plain answer"),
    );
    assert_scheme_plain_ink(
        &alert_root,
        Key::of("extra"),
        base,
        &format!("{scheme:?} {layout_name} Alert content plain button"),
    );

    let form_view: View<u8> = super::super::form_dialog(
        "Rename",
        button("More").floating().expand_width().key("form-extra"),
    )
    .cancel("Cancel", 0)
    .confirm("Save", Some(1))
    .into();
    let form_root = crate::draw::drawn_in_style(form_view, flipped, width, height);
    assert_scheme_plain_ink(
        &form_root,
        Key::of("cancel"),
        base,
        &format!("{scheme:?} {layout_name} FormDialog cancel"),
    );
    assert_scheme_plain_ink(
        &form_root,
        Key::of("form-extra"),
        base,
        &format!("{scheme:?} {layout_name} FormDialog content plain button"),
    );

    let busy_view: View<u8> = super::super::busy_dialog("Working", "Please wait")
        .cancel("Cancel", 0)
        .into();
    let busy_root = crate::draw::drawn_in_style(busy_view, flipped, width, height);
    assert_scheme_plain_ink(
        &busy_root,
        Key::of("cancel"),
        base,
        &format!("{scheme:?} {layout_name} BusyDialog cancel"),
    );
}

#[test]
fn opaque_modal_dialogs_keep_scheme_plain_button_ink_under_flipped_glass_polarity() {
    use crate::button::button;
    use meridian_style::{Scheme, Tier};

    for (scheme, flipped_dark_ink) in [(Scheme::Dark, true), (Scheme::Light, false)] {
        let base = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });
        let flipped = base.for_glass_polarity(flipped_dark_ink);
        assert_ne!(flipped.glass_dark_ink(), base.glass_dark_ink());

        let outside = View::from(button::<()>("Outside").floating()).styled_in(&flipped);
        assert_eq!(
            outside.look.foreground,
            Some(flipped.app_glass_surface(Tier::Bar).foreground.into()),
            "{scheme:?}: floating controls outside opaque dialogs keep flipped backdrop polarity"
        );

        assert_dialogs_follow_scheme_ink(&base, &flipped, (600.0, 500.0), "wide");
        assert_dialogs_follow_scheme_ink(&base, &flipped, (360.0, 500.0), "narrow");
    }
}

#[test]
fn disabled_form_dialog_confirm_relies_on_insensitive_without_double_opacity() {
    use crate::view::Key;

    let style = Style::new(Choices::default());
    let form: View<u8> = super::super::form_dialog("Rename", crate::empty())
        .cancel("Cancel", 0)
        .confirm("Save", None)
        .no_scrim()
        .into();
    let root = crate::draw::drawn_in_style(form, &style, 600.0, 500.0);
    let confirm = keyed(&root, Key::of("confirm")).expect("disabled confirm button");
    assert!(confirm.handlers.insensitive());
    assert_eq!(confirm.look.opacity, 1.0);
}
