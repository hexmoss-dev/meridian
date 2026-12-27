use super::*;

#[test]
fn a_pipe_is_told_by_what_it_is_without_waiting_for_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("notes.txt");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &pipe,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = told.send(Database::default().guess_file(&pipe));
    });
    let kind = heard.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(kind.as_deref(), Ok(FIFO));
    assert_eq!(
        Database::default().guess_file(Path::new("/dev/null")),
        CHARACTER_DEVICE
    );
    assert_eq!(Database::default().guess_file(dir.path()), FOLDER);
}

fn magic_line(indent: &str, start: usize, value: &[u8], extra: &[u8]) -> Vec<u8> {
    let mut line = format!("{indent}>{start}=").into_bytes();
    line.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
    line.extend_from_slice(value);
    line.extend_from_slice(extra);
    line.push(b'\n');
    line
}

fn database() -> (tempfile::TempDir, Database) {
    let root = tempfile::tempdir().unwrap();
    let (user, system) = (root.path().join("user"), root.path().join("system"));
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&system).unwrap();
    fs::write(
        system.join("globs2"),
        "# comment\n\
             50:image/png:*.png\n\
             50:text/x-csrc:*.c:cs\n\
             50:text/x-c++src:*.C:cs\n\
             50:application/x-tar:*.tar\n\
             55:application/x-compressed-tar:*.tar.gz\n\
             50:application/gzip:*.gz\n\
             50:text/x-makefile:[Mm]akefile\n\
             50:application/x-old:*.old\n\
             50:application/x-ambiguous-a:*.amb\n\
             50:application/x-ambiguous-b:*.amb\n\
             50:application/x-sharedlib:*.so\n\
             50:text/x-dockerfile:dockerfile.*\n\
             50:application/vnd.ms-publisher:*.pub\n\
             50:text/x-ssh-public-key:*.pub\n",
    )
    .unwrap();
    fs::write(user.join("globs2"), "50:application/x-old:__NOGLOBS__\n").unwrap();
    let mut magic = b"MIME-Magic\0\n".to_vec();
    magic.extend_from_slice(b"[50:image/png]\n");
    magic.extend(magic_line("", 0, b"\x89PNG", b""));
    magic.extend_from_slice(b"[60:application/x-ambiguous-b]\n");
    magic.extend(magic_line("", 0, b"AMB", b""));
    magic.extend(magic_line("1", 4, b"B", b"+8"));
    magic.extend_from_slice(b"[80:application/x-sure]\n");
    magic.extend(magic_line("", 0, b"SURE", b""));
    magic.extend_from_slice(b"[40:application/x-masked]\n");
    magic.extend(magic_line("", 2, b"\xf0\x0f", b"&\xf0\xff"));
    fs::write(system.join("magic"), magic).unwrap();
    fs::write(system.join("aliases"), "image/x-png image/png\n").unwrap();
    fs::write(
        system.join("subclasses"),
        "application/x-compressed-tar application/gzip\ntext/x-c++src text/x-csrc\n\
             text/x-ssh-public-key text/plain\n",
    )
    .unwrap();
    fs::write(
        system.join("icons"),
        "application/x-tar:package-x-generic\n",
    )
    .unwrap();
    fs::write(system.join("generic-icons"), "text/x-csrc:text-x-script\n").unwrap();
    let database = Database::load_from(&[user, system]);
    (root, database)
}

#[test]
fn a_name_tells_its_type_by_weight_length_and_case() {
    let (_root, database) = database();
    assert_eq!(database.by_name("A.PNG"), ["image/png"]);
    assert_eq!(database.by_name("main.c"), ["text/x-csrc"]);
    assert_eq!(database.by_name("main.C"), ["text/x-c++src"]);
    assert_eq!(
        database.by_name("a.tar.gz"),
        ["application/x-compressed-tar", "application/gzip"]
    );
    assert_eq!(database.by_name("Makefile"), ["text/x-makefile"]);
    assert_eq!(database.by_name("makefile"), ["text/x-makefile"]);
    assert_eq!(database.by_name("Rakefile"), [""; 0]);
    assert_eq!(database.by_name("x.old"), [""; 0]);
    assert_eq!(database.by_name("x.amb").len(), 2);
}

#[test]
fn content_decides_where_a_name_cannot() {
    let (_root, database) = database();
    assert_eq!(
        database.guess(Some("x.amb"), Some(b"AMB ....B..")),
        "application/x-ambiguous-b"
    );
    // The child rule has to match too, within its range.
    assert_eq!(database.guess(None, Some(b"AMB ............B")), TEXT);
    assert_eq!(database.guess(None, Some(b"\x89PNG\r\n")), "image/png");
    assert_eq!(
        database.guess(Some("photo"), Some(b"\x89PNG\r\n")),
        "image/png"
    );
    assert_eq!(
        database.guess(None, Some(b"\0\0\xf5\x0f")),
        "application/x-masked"
    );
    assert_eq!(database.guess(None, Some(b"plain words\n")), TEXT);
    assert_eq!(database.guess(None, Some(b"\0\x01\x02")), UNKNOWN);
    assert_eq!(database.guess(None, Some(b"")), EMPTY);
    assert_eq!(database.guess(Some("x.png"), None), "image/png");
    assert_eq!(database.guess(Some("x.unknown"), None), UNKNOWN);
}

#[test]
fn names_and_content_settle_conflicts_as_the_session_s_other_apps_do() {
    let (_root, database) = database();
    // A pattern counts only when no ending did.
    assert_eq!(
        database.by_name("dockerfile.so"),
        ["application/x-sharedlib"]
    );
    assert_eq!(database.by_name("dockerfile.txt"), ["text/x-dockerfile"]);
    // Text decides between names when no magic does.
    assert_eq!(
        database.guess(Some("id.pub"), Some(b"ssh-ed25519 AAAA someone\n")),
        "text/x-ssh-public-key"
    );
    assert_eq!(
        database.guess(Some("id.pub"), Some(b"\x01\x02")),
        "application/vnd.ms-publisher"
    );
    assert_eq!(database.guess(Some("x.amb"), Some(b"")), EMPTY);
    assert_eq!(
        database.guess(Some("x.amb"), Some(b"SURE")),
        "application/x-sure"
    );
    // Only the first bytes tell text.
    let mut late = vec![b'a'; 200];
    late.push(1);
    assert_eq!(database.guess(None, Some(&late)), TEXT);
}

#[test]
fn types_know_their_parents_aliases_and_icons() {
    let (_root, database) = database();
    assert!(database.is_a("application/x-compressed-tar", "application/gzip"));
    assert!(database.is_a("text/x-c++src", "text/plain"));
    assert!(database.is_a("image/x-png", "image/*"));
    assert!(database.is_a("image/png", UNKNOWN));
    assert!(!database.is_a(FOLDER, UNKNOWN));
    assert!(!database.is_a("application/gzip", "application/x-compressed-tar"));
    assert_eq!(database.icon("application/x-tar"), "package-x-generic");
    assert_eq!(database.icon("image/x-png"), "image-png");
    assert_eq!(database.generic_icon("text/x-csrc"), "text-x-script");
    assert_eq!(database.generic_icon("image/png"), "image-x-generic");
}

#[test]
fn the_installed_database_is_read() {
    let database = Database::load();
    if database.literals.is_empty() && database.dot_suffixes.is_empty() {
        return;
    }
    assert_eq!(database.guess(Some("photo.jpg"), None), "image/jpeg");
    assert_eq!(database.guess(None, Some(b"%PDF-1.7\n")), "application/pdf");
}

#[test]
fn unambiguous_extension_guesses_without_reading_file() {
    let (root, database) = database();
    // A non-existent path with a unique extension resolves by name alone.
    let missing = root.path().join("never-opened.png");
    assert_eq!(database.guess_file(&missing), "image/png");
}

#[test]
fn malformed_magic_offsets_and_ranges_do_not_overflow_or_stall() {
    let root = tempfile::tempdir().expect("temp dir");
    let dir = root.path().join("mime");
    fs::create_dir_all(&dir).expect("create mime dir");

    let mut overflow_magic = b"MIME-Magic\0\n[50:application/x-overflow]\n>".to_vec();
    overflow_magic.extend_from_slice(usize::MAX.to_string().as_bytes());
    overflow_magic.extend_from_slice(b"=\x00\x01x+1\n");
    fs::write(dir.join("magic"), &overflow_magic).expect("write overflow magic");
    let db = Database::load_from(std::slice::from_ref(&dir));
    assert_eq!(db.guess(None, Some(b"x")), TEXT);

    let huge_range = b"MIME-Magic\0\n[50:application/x-range]\n>0=\x00\x01z+9999999999\n\
              [50:application/x-huge-start]\n>99999999999999999999999999999=\x00\x01a\n";
    fs::write(dir.join("magic"), huge_range).expect("write range magic");
    let db = Database::load_from(std::slice::from_ref(&dir));
    let started = std::time::Instant::now();
    assert_eq!(db.guess(None, Some(b"abc")), TEXT);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "magic scan stalled for {:?}",
        started.elapsed()
    );

    let mut match_end = b"MIME-Magic\0\n[50:application/x-end]\n>0=\x00\x01z+".to_vec();
    match_end.extend_from_slice(usize::MAX.to_string().as_bytes());
    match_end.push(b'\n');
    fs::write(dir.join("magic"), &match_end).expect("write match-end magic");
    let db = Database::load_from(std::slice::from_ref(&dir));
    assert_eq!(db.guess(None, Some(b"abz")), "application/x-end");
}

#[test]
fn missing_and_unreadable_files_are_not_classified_as_zerosize() {
    let (root, database) = database();
    let missing = root.path().join("does-not-exist-no-ext");
    assert_ne!(database.guess_file(&missing), EMPTY);
}

#[test]
fn magic_rules_parse_lazily_on_first_content_sniff() {
    let (root, database) = database();
    assert!(
        database.magic.get().is_none(),
        "load_from must not eagerly parse magic rules"
    );
    assert_eq!(database.by_name("A.PNG"), ["image/png"]);
    assert_eq!(database.guess(Some("A.PNG"), None), "image/png");
    assert_eq!(
        database.guess_file(&root.path().join("never-opened.png")),
        "image/png"
    );
    assert!(
        database.magic.get().is_none(),
        "glob-only lookups must not trigger magic parsing"
    );

    let mystery = root.path().join("mystery-image");
    fs::write(&mystery, b"\x89PNG\r\n\x1a\n").unwrap();
    assert_eq!(database.guess_file(&mystery), "image/png");
    assert!(
        database.magic.get().is_some(),
        "content sniff must initialize magic rules on first use"
    );
    assert_eq!(
        database.guess(Some("x.amb"), Some(b"AMB ....B..")),
        "application/x-ambiguous-b"
    );
}

#[test]
fn load_from_skips_oversized_and_fifo_mime_tables() {
    use std::{os::unix::fs::OpenOptionsExt as _, sync::mpsc, time::Duration};

    let root = tempfile::tempdir().unwrap();
    let dir = root.path().to_path_buf();
    let mut oversized = "# ".to_owned();
    oversized.push_str(&"a".repeat(2 * 1024 * 1024 + 128));
    oversized.push_str("\n50:application/x-oversized:*.ovz\n");
    fs::write(dir.join("globs2"), oversized).unwrap();

    let fifo = dir.join("aliases");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let dir_for_thread = dir.clone();
    let handle = std::thread::spawn(move || {
        let db = Database::load_from(&[dir_for_thread]);
        let _ = tx.send(db.by_name("sample.ovz"));
    });
    let received = rx.recv_timeout(Duration::from_millis(500));
    if received.is_err() {
        let _ = fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
    }
    let _ = handle.join();
    let matched = received.expect("Database::load_from must not block on FIFO");
    assert!(
        matched.is_empty(),
        "oversized globs2 table must be skipped, got {matched:?}"
    );
}

#[test]
fn glob_match_multi_star_non_match_completes_quickly() {
    assert!(glob_match("*.tar.gz", "archive.tar.gz"));
    assert!(glob_match("file?[0-9].txt", "fileA7.txt"));
    assert!(!glob_match("file?[!0-9].txt", "fileA7.txt"));
    assert!(glob_match("file?[a-z].txt", "fileAk.txt"));
    assert!(glob_match("unclosed[bracket", "unclosed[bracket"));

    let pattern = "*a*a*a*a*a*a*a*a*a*a*b";
    let input = format!("{}c", "a".repeat(40));
    let started = std::time::Instant::now();
    assert!(!glob_match(pattern, &input));
    assert!(
        started.elapsed() < std::time::Duration::from_millis(50),
        "glob_match backtracked for {:?}",
        started.elapsed()
    );
}

fn max_rule_depth(rules: &[Rule]) -> usize {
    let mut stack: Vec<(&Rule, usize)> = rules.iter().map(|rule| (rule, 1)).collect();
    let mut deepest = 0;
    while let Some((rule, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        for child in &rule.children {
            stack.push((child, depth + 1));
        }
    }
    deepest
}

#[test]
fn deeply_nested_magic_rules_do_not_overflow_stack() {
    let mut raw = b"MIME-Magic\0\n[50:application/x-deep]\n".to_vec();
    for indent in 0..20_000 {
        raw.extend_from_slice(format!("{indent}>0=\x00\x01a\n").as_bytes());
    }
    let sections = parse_magic(&raw);
    assert_eq!(sections.len(), 1);
    assert!(
        max_rule_depth(&sections[0].rules) <= MAX_MAGIC_DEPTH,
        "magic tree depth exceeded cap: {}",
        max_rule_depth(&sections[0].rules)
    );
    assert!(sections[0].rules.iter().any(|rule| rule.matches(b"a")));
}
