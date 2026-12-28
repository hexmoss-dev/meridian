use super::*;

fn read(group: &str) -> Option<Setting> {
    let keyfile = KeyFile::parse(group);
    let name = keyfile.groups().next()?.to_owned();
    Setting::read(&keyfile, &name)
}

#[test]
fn a_space_is_as_wide_as_set_in_pixels_or_as_a_share_of_the_display() {
    let mut panel = Panel::default();
    assert_eq!(SpaceWidth::of(&panel, "space"), SpaceWidth::Pixels(16));
    for (instance, width) in [("space#2", 10), ("space#3", 80)] {
        set(
            &mut panel,
            instance,
            SPACE_WIDTH,
            &AppletValue::Number(width),
        );
        set(
            &mut panel,
            instance,
            SPACE_UNIT,
            &AppletValue::Text("percent".to_owned()),
        );
    }
    assert_eq!(SpaceWidth::of(&panel, "space#2"), SpaceWidth::Percent(10));
    assert_eq!(SpaceWidth::of(&panel, "space#3"), SpaceWidth::Percent(50));
    assert!((SpaceWidth::Percent(10).along(1200.0) - 120.0).abs() < f32::EPSILON);
    assert!((SpaceWidth::Pixels(16).along(1200.0) - 16.0).abs() < f32::EPSILON);
}

#[test]
fn a_setting_is_typed_with_a_default_of_its_type() {
    let units = read(
        "[Setting units]\nType=choice\nName=Units\nChoices=metric;imperial;\n\
         ChoiceNames=Metric;Imperial;\nDefault=imperial\n",
    )
    .expect("a setting");
    assert_eq!(units.key, "units");
    assert_eq!(
        units.kind,
        Kind::Choice(vec![
            ("metric".to_owned(), "Metric".to_owned()),
            ("imperial".to_owned(), "Imperial".to_owned())
        ])
    );
    assert_eq!(units.default, AppletValue::Text("imperial".to_owned()));
    let every =
        read("[Setting every]\nType=number\nMin=5\nMax=60\nDefault=600\n").expect("a setting");
    assert_eq!(every.default, AppletValue::Number(60));
    assert!(read("[Setting odd]\nType=sound\n").is_none());
}

fn faults(group: &str) -> Vec<SettingFault> {
    let keyfile = KeyFile::parse(group);
    let name = keyfile.groups().next().expect("a group").to_owned();
    Setting::faults(&keyfile, &name)
}

#[test]
fn a_setting_left_out_or_read_otherwise_than_written_is_told_why() {
    assert_eq!(
        faults("[Setting units]\nType=choice\nChoices=metric;imperial;\nDefault=metric\n"),
        []
    );
    assert_eq!(
        faults("[Setting every]\nType=number\nMin=5\nMax=60\nDefault=30\n"),
        []
    );
    assert_eq!(faults("[Setting odd]\nName=Odd\n"), [SettingFault::NoType]);
    assert_eq!(
        faults("[Setting odd]\nType=sound\n"),
        [SettingFault::Type("sound".to_owned())]
    );
    assert_eq!(
        faults("[Setting units]\nType=choice\n"),
        [SettingFault::NoChoices]
    );
    assert_eq!(
        faults(
            "[Setting units]\nType=choice\nChoices=metric;imperial;\nChoiceNames=Metric;\n\
             Default=kelvin\n"
        ),
        [
            SettingFault::ChoiceNames(1, 2),
            SettingFault::Default("kelvin".to_owned())
        ]
    );
    assert_eq!(
        faults("[Setting every]\nType=number\nMin=five\nMax=60\nDefault=600\n"),
        [
            SettingFault::NotWhole("Min", "five".to_owned()),
            SettingFault::Default("600".to_owned())
        ]
    );
    assert_eq!(
        faults("[Setting every]\nType=number\nMin=60\nMax=5\nDefault=10\n"),
        []
    );
    assert_eq!(
        faults("[Setting on]\nType=switch\nDefault=yes\n"),
        [SettingFault::Default("yes".to_owned())]
    );
    assert_eq!(
        faults("[Setting tint]\nType=color\nDefault=red\n"),
        [SettingFault::Default("red".to_owned())]
    );
    assert_eq!(
        faults("[Setting token]\nType=secret\nDefault=hunter2\n"),
        [SettingFault::Default("hunter2".to_owned())]
    );
}

#[test]
fn a_file_setting_asks_for_a_file_or_a_folder_among_what_its_filters_match() {
    let picture =
        read("[Setting picture]\nType=file\nFilters=image/png;*.jpg;\n").expect("a setting");
    assert_eq!(
        picture.kind,
        Kind::File {
            folder: false,
            filters: vec!["image/png".to_owned(), "*.jpg".to_owned()]
        }
    );
    let folder = read("[Setting folder]\nType=file\nFolder=true\n").expect("a setting");
    assert_eq!(
        folder.kind,
        Kind::File {
            folder: true,
            filters: Vec::new()
        }
    );
}

#[test]
fn a_number_whose_bounds_are_written_the_wrong_way_round_takes_them_in_order() {
    let every =
        read("[Setting every]\nType=number\nMin=60\nMax=5\nDefault=90\n").expect("a setting");
    assert_eq!(every.kind, Kind::Number(5, 60));
    assert_eq!(every.default, AppletValue::Number(60));
}

#[test]
fn a_value_kept_that_the_setting_does_not_take_is_its_default() {
    let every =
        read("[Setting every]\nType=number\nMin=5\nMax=60\nDefault=10\n").expect("a setting");
    assert!(every.takes(&AppletValue::Number(30)));
    assert!(!every.takes(&AppletValue::Number(90)));
    assert!(!every.takes(&AppletValue::Text("30".to_owned())));
}

#[test]
fn empty_setting_keys_and_empty_choices_are_rejected() {
    assert!(read("[Setting ]\nType=text\n").is_none());
    assert!(read("[Setting    ]\nType=text\n").is_none());
    assert!(read("[Setting units]\nType=choice\n").is_none());
    assert!(read("[Setting units]\nType=choice\nChoices=\n").is_none());
}

#[test]
fn remove_is_pure_on_threads_without_main_loop_and_reports_kept_secrets() {
    let mut panel = Panel::default();
    set(&mut panel, "someone/weather", "token", &secret_kept());
    set(
        &mut panel,
        "someone/clock",
        "city",
        &AppletValue::Text("Kyiv".to_owned()),
    );
    let (had_secret, had_plain) = std::thread::spawn(move || {
        let had_secret = remove(&mut panel, "someone/weather");
        let had_plain = remove(&mut panel, "someone/clock");
        assert!(panel.applet_settings.is_empty());
        (had_secret, had_plain)
    })
    .join()
    .expect("remove must not panic without meridian_loop::Loop");
    assert!(had_secret);
    assert!(!had_plain);
}
