use super::*;

#[test]
fn an_accelerator_is_kept_one_way_and_shown_as_it_is_pressed() {
    assert_eq!(
        canonical("<Alt><ctrl>M").as_deref(),
        Some("<Control><Alt>m")
    );
    // Page_Up or Prior, as libxkbcommon names the key.
    let paged = canonical("<Super><Shift>Page_Up").unwrap();
    assert!(paged.starts_with("<Shift><Super>"));
    assert!(same(&paged, "<Shift><Super>Page_Up"));
    assert_eq!(canonical("<Hyper>a"), None);
    assert_eq!(canonical("<Control>"), None);
    assert_eq!(label("<Control><Alt>m"), "Ctrl+Alt+M");
    assert_eq!(label("<Shift>Page_Up"), "Shift+Page Up");
    assert_eq!(label("<Super>Left"), "Super+←");
    assert_eq!(label("<Super>space"), "Super+Space");
    assert_eq!(label("nonsense key"), "");
    assert_eq!(label("<Super>Above_Tab"), "Super+`");
    assert_eq!(label("<Super>KP_Add"), "Super+KP +");
    assert_eq!(label("<Super>plus"), "Super++");
    assert_eq!(label("KP_Enter"), "KP Enter");
}

#[test]
fn a_function_key_is_shown_by_what_it_does() {
    assert_eq!(label("XF86AudioRaiseVolume"), "Volume Up");
    assert_eq!(label("XF86AudioLowerVolume"), "Volume Down");
    assert_eq!(label("XF86AudioMute"), "Mute");
    assert_eq!(label("XF86AudioMicMute"), "Mic Mute");
    assert_eq!(label("XF86AudioPlay"), "Play");
    assert_eq!(label("XF86AudioPause"), "Pause");
    assert_eq!(label("XF86AudioNext"), "Next Track");
    assert_eq!(label("XF86AudioPrev"), "Previous Track");
    assert_eq!(label("XF86MonBrightnessUp"), "Brightness Up");
    assert_eq!(label("XF86MonBrightnessDown"), "Brightness Down");
    assert_eq!(label("<Super>XF86PowerOff"), "Super+Power Off");
    assert_eq!(label("XF86WLAN"), "WLAN");
    assert_eq!(label("XF86Switch_VT_1"), "Switch VT 1");
    assert!(same("XF86AudioMute", "xf86audiomute"));
}

#[test]
fn keypad_shortcuts_are_listed_only_when_they_are_all_there_is() {
    let listed_of = |accelerators: &[&str]| {
        listed(
            &accelerators
                .iter()
                .map(|&text| text.to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(listed_of(&["<Super>KP_Add"]), [["Super", "KP +"]]);
    assert_eq!(
        listed_of(&["<Super>KP_Add", "<Super>plus"]),
        [["Super", "+"]]
    );
    assert_eq!(listed_of(&["<Super>a", "<Super>b", "<Super>c"]).len(), 2);
    assert_eq!(listed_of(&[]), [] as [Vec<String>; 0]);
}

#[test]
fn a_shortcut_is_struck_by_its_key_or_by_what_shift_makes_of_it() {
    let pressed = |keysym: u32, plain: u32, shift: bool| Keystroke {
        keysym: Keysym::new(keysym),
        plain: Keysym::new(plain),
        text: String::new(),
        modifiers: Modifiers {
            shift,
            control: true,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    };
    let question = pressed(xkb::keysyms::KEY_question, xkb::keysyms::KEY_slash, true);
    assert!(struck(&question, "<Control>question"));
    assert!(struck(&question, "<Shift><Control>slash"));
    let slash = pressed(xkb::keysyms::KEY_slash, xkb::keysyms::KEY_slash, false);
    assert!(!struck(&slash, "<Control>question"));
    let big_q = pressed(xkb::keysyms::KEY_Q, xkb::keysyms::KEY_q, true);
    assert!(!struck(&big_q, "<Control>q"));
    assert!(struck(&big_q, "<Shift><Control>q"));
}

#[test]
fn a_shortcut_is_the_same_however_it_is_written() {
    assert!(same("<Super>H", "<Super>h"));
    assert!(same("<Primary>q", "<Control>q"));
    assert!(!same("<Super>h", "<Shift><Super>h"));
    assert!(!same("nonsense key", "nonsense key"));
    assert!(on_keypad("<Control>KP_Add"));
    assert!(!on_keypad("<Control>plus"));
}

#[test]
fn non_latin_layout_shortcuts_fall_back_to_latin_keysym() {
    let with_latin =
        |keysym: Keysym, plain: Keysym, latin: Keysym, modifiers: Modifiers| Keystroke {
            keysym,
            plain,
            text: String::new(),
            modifiers,
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: Some(latin),
        };
    let ctrl = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    let ctrl_shift = Modifiers {
        shift: true,
        ..ctrl
    };
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let super_mod = Modifiers {
        logo: true,
        ..Modifiers::default()
    };
    let shift_only = Modifiers {
        shift: true,
        ..Modifiers::default()
    };

    let ctrl_w = with_latin(Keysym::Cyrillic_tse, Keysym::Cyrillic_tse, Keysym::w, ctrl);
    assert_eq!(of(&ctrl_w).as_deref(), Some("<Control>w"));
    assert!(struck(&ctrl_w, "<Control>w"));
    assert!(struck(&ctrl_w, "<Primary>w"));

    let ctrl_shift_n = with_latin(
        Keysym::Cyrillic_TE,
        Keysym::Cyrillic_te,
        Keysym::n,
        ctrl_shift,
    );
    assert_eq!(of(&ctrl_shift_n).as_deref(), Some("<Shift><Control>n"));
    assert!(struck(&ctrl_shift_n, "<Shift><Control>n"));
    assert!(!struck(&ctrl_shift_n, "<Control>n"));

    let ctrl_shift_z = with_latin(
        Keysym::Cyrillic_YA,
        Keysym::Cyrillic_ya,
        Keysym::z,
        ctrl_shift,
    );
    assert_eq!(of(&ctrl_shift_z).as_deref(), Some("<Shift><Control>z"));
    assert!(struck(&ctrl_shift_z, "<Shift><Control>z"));
    assert!(!struck(&ctrl_shift_z, "<Control>z"));

    let alt_s = with_latin(Keysym::Ukrainian_i, Keysym::Ukrainian_i, Keysym::s, alt);
    assert_eq!(of(&alt_s).as_deref(), Some("<Alt>s"));
    assert!(struck(&alt_s, "<Alt>s"));

    let super_q = with_latin(
        Keysym::Cyrillic_shorti,
        Keysym::Cyrillic_shorti,
        Keysym::q,
        super_mod,
    );
    assert_eq!(of(&super_q).as_deref(), Some("<Super>q"));
    assert!(struck(&super_q, "<Super>q"));

    let shift_n = with_latin(
        Keysym::Cyrillic_TE,
        Keysym::Cyrillic_te,
        Keysym::n,
        shift_only,
    );
    assert!(!struck(&shift_n, "<Shift>n"));

    let latin_ctrl_q = with_latin(Keysym::q, Keysym::q, Keysym::a, ctrl);
    assert_eq!(of(&latin_ctrl_q).as_deref(), Some("<Control>q"));
    assert!(struck(&latin_ctrl_q, "<Control>q"));
    assert!(!struck(&latin_ctrl_q, "<Control>a"));
}

#[test]
fn modifier_parts_order_ctrl_before_shift() {
    assert_eq!(parts("<Shift><Control>n"), ["Ctrl", "Shift", "N"]);
    assert_eq!(label("<Control><Shift>n"), "Ctrl+Shift+N");
    assert_eq!(
        parts("<Super><Alt><Shift><Control>k"),
        ["Ctrl", "Shift", "Alt", "Super", "K"]
    );
    assert_eq!(
        label("<Super><Alt><Shift><Control>k"),
        "Ctrl+Shift+Alt+Super+K"
    );
}

#[test]
fn backspace_accelerator_formats_with_sentence_case_label() {
    assert_eq!(label("BackSpace"), "Backspace");
    assert_eq!(label("<Control>BackSpace"), "Ctrl+Backspace");
    assert_eq!(parts("<Alt>BackSpace"), ["Alt", "Backspace"]);
    assert_eq!(
        canonical("<Control>BackSpace").as_deref(),
        Some("<Control>BackSpace")
    );
}
