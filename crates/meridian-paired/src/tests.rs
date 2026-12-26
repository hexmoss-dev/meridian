use super::*;

#[test]
fn a_machine_kept_reads_back_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let mut machine = Machine::new(
        file_of(directory.path(), List::Pcs, "ab12"),
        "Desk\u{7}top",
        "pc.lan",
    );
    machine.size = Size::ThreeQuarters;
    machine.millihertz = Some(90_000);
    machine.quality = Quality::Faster;
    machine.qualities = Some(true);
    machine.keep().unwrap();
    assert_eq!(machine.name, "Desktop");
    assert_eq!(machines_in(directory.path(), List::Pcs), [machine.clone()]);
    assert_eq!(machine.key(), "ab12");
    let mode = fs::metadata(&machine.file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_file_from_before_any_choice_reads_as_automatic() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Devices, "cd34");
    make_private_directory(file.parent().unwrap()).unwrap();
    fs::write(&file, "Tablet\n").unwrap();
    let machine = Machine::read(file).unwrap();
    assert_eq!(machine.name, "Tablet");
    assert_eq!(machine.size, Size::Automatic);
    assert_eq!(machine.quality, Quality::Automatic);
    assert_eq!((machine.millihertz, machine.qualities), (None, None));
}

#[test]
fn automatic_goes_from_the_largest_down() {
    assert_eq!(Size::parse("auto").unwrap().parts()[0], (1, 1));
    assert_eq!(Size::parse("half").unwrap().parts(), &[(1, 2)]);
    assert!(Size::parse("huge").is_err());
}

#[test]
fn parts_are_multiples_of_four() {
    assert_eq!(part_of(1921, (1, 1)), 1920);
    assert_eq!(part_of(1800, (3, 4)), 1348);
    assert_eq!(part_of(1438, (1, 2)), 716);
}

#[test]
fn machines_come_by_name_whatever_their_case() {
    let directory = tempfile::tempdir().unwrap();
    for (key, name) in [("1", "zeta"), ("2", "Alpha"), ("3", "beta")] {
        Machine::new(file_of(directory.path(), List::Pcs, key), name, "")
            .keep()
            .unwrap();
    }
    let names: Vec<String> = machines_in(directory.path(), List::Pcs)
        .into_iter()
        .map(|machine| machine.name)
        .collect();
    assert_eq!(names, ["Alpha", "beta", "zeta"]);
}

#[test]
fn machine_address_strips_newlines_and_control_characters() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Pcs, "ef56");
    let machine = Machine::new(file.clone(), "Host", "10.0.0.1\n1920x1080\n60000");
    machine.keep().unwrap();
    let read_back = Machine::read(file).unwrap();
    assert!(!read_back.address.contains('\n'));
    assert_eq!(read_back.size, Size::Automatic);
    assert_eq!(read_back.millihertz, None);
}

#[test]
fn machine_read_rejects_oversized_file() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Pcs, "ff99");
    make_private_directory(file.parent().unwrap()).unwrap();
    let mut oversized = "Host\n10.0.0.1\nauto\n\nauto\n\n".to_owned();
    oversized.push_str(&"x".repeat(20 * 1024));
    fs::write(&file, oversized).unwrap();
    assert_eq!(Machine::read(file), None);
}

#[test]
fn machines_in_skips_dotfiles_and_temp_staging_files() {
    let directory = tempfile::tempdir().unwrap();
    let kept = Machine::new(
        file_of(directory.path(), List::Pcs, "deadbeef"),
        "Workstation",
        "10.0.0.2",
    );
    kept.keep().unwrap();
    let pcs_dir = directory.path().join(List::Pcs.directory());
    fs::write(
        pcs_dir.join(".deadbeef.1234.0.tmp"),
        "Workstation\n10.0.0.2\n",
    )
    .unwrap();
    fs::write(pcs_dir.join("stale.tmp"), "Stale\n10.0.0.3\n").unwrap();

    let found = machines_in(directory.path(), List::Pcs);
    assert_eq!(found, [kept]);
}

#[test]
fn machine_read_sanitizes_control_characters_in_name_and_address() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Pcs, "beef");
    make_private_directory(file.parent().unwrap()).unwrap();
    let long_prefix = "A".repeat(NAME_LENGTH + 20);
    fs::write(&file, format!("{long_prefix}\x07\x1b\n 10.0.0.9\x07 \n")).unwrap();

    let read_back = Machine::read(file).unwrap();
    assert_eq!(read_back.name.chars().count(), NAME_LENGTH);
    assert!(read_back.name.chars().all(|ch| !ch.is_control()));
    assert_eq!(read_back.address, "10.0.0.9");
}
