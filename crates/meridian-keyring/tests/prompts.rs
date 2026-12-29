//! The daemon's prompts, answered by a system prompter that stands in for
//! the user: unlocking, the first login keyring, a password changed
//! elsewhere, starting over and changing a password.

#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use futures_util::StreamExt as _;
use meridian_keyring::control;
use meridian_testing::wait_until;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy};

use crate::support::*;

/// A home whose login keyring holds one secret, its daemon restarted so
/// that it is locked.
fn locked_home(password: &str) -> Home {
    let mut home = Home::new();
    assert_eq!(home.login(password), control::DONE);
    home.secret_tool(&["store", "--label=Mail", "user", "me"], "hunter2");
    home.restart();
    home
}

fn lookup(home: &Home) -> std::process::Output {
    home.command("secret-tool")
        .args(["lookup", "user", "me"])
        .output()
        .unwrap()
}

#[test]
fn an_app_waits_for_the_user_to_unlock() {
    let home = locked_home("correct horse");
    let user = User::answering(&home, &[("yes", Some("correct horse"))]);
    let output = lookup(&home);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hunter2");
    assert_eq!(user.asked().len(), 1);
    assert!(
        user.text(0, "message").contains("Login Keyring"),
        "{:?}",
        user.asked()
    );
    assert_eq!(user.text(0, "meridian-other-label"), "");
    assert_eq!(user.service.calls_to("StopPrompting").len(), 1);
}

#[test]
fn a_wrong_password_is_asked_again_with_a_warning() {
    let home = locked_home("correct horse");
    let user = User::answering(
        &home,
        &[("yes", Some("wrong")), ("yes", Some("correct horse"))],
    );
    let output = lookup(&home);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hunter2");
    assert_eq!(user.asked().len(), 2);
    assert_eq!(user.text(0, "warning"), "");
    assert_ne!(user.text(1, "warning"), "");
}

#[test]
fn giving_up_leaves_it_locked() {
    let home = locked_home("correct horse");
    let user = User::answering(&home, &[("no", None)]);
    let output = lookup(&home);
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert_eq!(user.asked().len(), 1);
    let connection = home.bus.connect();
    assert_eq!(
        bool::try_from(property(&connection, LOGIN, COLLECTION, "Locked")).ok(),
        Some(true)
    );
}

#[test]
fn without_a_prompter_the_prompt_is_dismissed() {
    let home = locked_home("correct horse");
    let output = lookup(&home);
    assert_eq!(output.stdout, [] as [u8; 0]);
}

#[test]
fn the_first_app_has_the_login_keyring_made_with_a_chosen_password() {
    let mut home = Home::new();
    let user = User::answering(&home, &[("yes", Some("chosen"))]);
    home.secret_tool(&["store", "--label=Mail", "user", "me"], "hunter2");
    assert_eq!(user.asked().len(), 1);
    assert!(bool::try_from(&user.asked()[0]["password-new"]).unwrap());
    assert!(home.keyrings().join("login.keyring").exists());
    home.restart();
    assert_eq!(home.login("chosen"), control::DONE);
    assert_eq!(home.secret_tool(&["lookup", "user", "me"], ""), "hunter2");
}

#[test]
fn an_empty_password_is_refused() {
    let home = Home::new();
    let user = User::answering(&home, &[("yes", Some("")), ("yes", Some("chosen"))]);
    home.secret_tool(&["store", "--label=Mail", "user", "me"], "hunter2");
    assert_eq!(user.asked().len(), 2);
    assert_ne!(user.text(1, "warning"), "");
}

#[test]
fn a_login_password_changed_elsewhere_is_asked_for_once() {
    let mut home = locked_home("old");
    assert_eq!(home.login("new"), control::WRONG_PASSWORD);
    let user = User::answering(&home, &[("yes", Some("old"))]);
    let output = lookup(&home);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hunter2");
    assert_eq!(user.text(0, "meridian-other-label"), "Start Over");
    assert!(
        user.text(0, "description").contains("previous"),
        "{:?}",
        user.asked()
    );
    home.restart();
    assert_eq!(home.login("new"), control::DONE);
    assert_eq!(home.secret_tool(&["lookup", "user", "me"], ""), "hunter2");
}

#[test]
fn a_password_the_lock_screen_hands_over_is_not_kept() {
    let home = locked_home("old");
    assert_eq!(
        home.control(control::UNLOCK, &[b"new"]),
        control::WRONG_PASSWORD
    );
    let user = User::answering(&home, &[("yes", Some("old"))]);
    let output = lookup(&home);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hunter2");
    assert_eq!(user.text(0, "meridian-other-label"), "");
}

#[test]
fn starting_over_keeps_the_old_keyring_aside() {
    let mut home = locked_home("old");
    assert_eq!(home.login("new"), control::WRONG_PASSWORD);
    let before = std::fs::read(home.keyrings().join("login.keyring")).unwrap();
    let _user = User::answering(&home, &[("other", None)]);
    let output = lookup(&home);
    assert_eq!(output.stdout, [] as [u8; 0]);
    let aside: Vec<_> = std::fs::read_dir(home.keyrings())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("login.keyring.old-"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(
        std::fs::read(home.keyrings().join(&aside[0])).unwrap(),
        before
    );
    home.restart();
    assert_eq!(home.login("new"), control::DONE);
}

#[test]
fn change_lock_wraps_the_keyring_under_the_new_password() {
    let mut home = Home::new();
    assert_eq!(home.login("old"), control::DONE);
    let user = User::answering(&home, &[("yes", Some("old")), ("yes", Some("new"))]);
    let connection = home.bus.connect();
    let reply = call(&connection, ROOT, SERVICE, "ChangeLock", &(object(LOGIN),)).unwrap();
    let prompt: OwnedObjectPath = reply.body().deserialize().unwrap();
    call(
        &connection,
        prompt.as_str(),
        "org.freedesktop.Secret.Prompt",
        "Prompt",
        &("",),
    )
    .unwrap();
    wait_until("both passwords asked", || {
        user.service.calls_to("StopPrompting").len() == 1
    });
    assert!(bool::try_from(&user.asked()[1]["password-new"]).unwrap());
    home.restart();
    assert_eq!(home.login("old"), control::WRONG_PASSWORD);
    assert_eq!(home.login("new"), control::DONE);
}

#[test]
fn a_dismissed_prompt_takes_the_card_down() {
    let home = locked_home("correct horse");
    let user = User::answering(&home, &[("wait", None)]);
    let connection = home.bus.connect();
    let reply = call(
        &connection,
        ROOT,
        SERVICE,
        "Unlock",
        &(vec![object(LOGIN)],),
    )
    .unwrap();
    let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = reply.body().deserialize().unwrap();
    let prompting = "org.freedesktop.Secret.Prompt";
    call(&connection, prompt.as_str(), prompting, "Prompt", &("",)).unwrap();
    wait_until("the user asked", || user.asked().len() == 1);
    call(&connection, prompt.as_str(), prompting, "Dismiss", &()).unwrap();
    wait_until("the card taken down", || {
        user.service.calls_to("StopPrompting").len() == 1
    });
    assert_eq!(
        bool::try_from(property(&connection, LOGIN, COLLECTION, "Locked")).ok(),
        Some(true)
    );
}

#[test]
fn a_prompt_completes_dismissed_when_the_prompter_disconnects() {
    let home = locked_home("correct horse");
    let user = User::answering(&home, &[("wait", None)]);
    let connection = home.bus.connect();
    let reply = call(
        &connection,
        ROOT,
        SERVICE,
        "Unlock",
        &(vec![object(LOGIN)],),
    )
    .unwrap();
    let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = reply.body().deserialize().unwrap();
    let prompt_path = prompt.as_str().to_owned();
    let proxy = zbus::block_on(Proxy::new(
        &connection,
        NAME,
        prompt_path.as_str(),
        "org.freedesktop.Secret.Prompt",
    ))
    .unwrap();
    let mut completed = zbus::block_on(proxy.receive_signal("Completed")).unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(signal) = zbus::block_on(completed.next()) {
            let (dismissed, _): (bool, OwnedVariant) = signal.body().deserialize().unwrap();
            let _ = done_tx.send(dismissed);
        }
    });
    call(
        &connection,
        prompt_path.as_str(),
        "org.freedesktop.Secret.Prompt",
        "Prompt",
        &("",),
    )
    .unwrap();
    wait_until("the user asked", || user.asked().len() == 1);
    drop(user);
    let dismissed = done_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("prompt must emit Completed when prompter disconnects");
    assert!(dismissed);
}

fn collection_paths(connection: &Connection) -> Vec<String> {
    let paths: Vec<OwnedObjectPath> = property(connection, ROOT, SERVICE, "Collections")
        .try_into()
        .unwrap();
    paths
        .into_iter()
        .map(|path| path.as_str().to_owned())
        .collect()
}

fn start_create_collection(
    connection: &Connection,
    label: &str,
    alias: &str,
) -> std::sync::mpsc::Receiver<(bool, OwnedVariant)> {
    let props = std::collections::HashMap::from([(
        format!("{COLLECTION}.Label"),
        meridian_testing::value(label),
    )]);
    let reply = call(
        connection,
        ROOT,
        SERVICE,
        "CreateCollection",
        &(props, alias),
    )
    .unwrap();
    let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize().unwrap();
    let prompt_path = prompt.as_str().to_owned();
    let proxy = zbus::block_on(Proxy::new(
        connection,
        NAME,
        prompt_path.as_str(),
        "org.freedesktop.Secret.Prompt",
    ))
    .unwrap();
    let mut completed = zbus::block_on(proxy.receive_signal("Completed")).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(signal) = zbus::block_on(completed.next()) {
            let body: (bool, OwnedVariant) = signal.body().deserialize().unwrap();
            let _ = tx.send(body);
        }
    });
    call(
        connection,
        prompt_path.as_str(),
        "org.freedesktop.Secret.Prompt",
        "Prompt",
        &("",),
    )
    .unwrap();
    rx
}

#[test]
fn concurrent_create_collection_prompts_do_not_overwrite_existing_keyring() {
    let home = Home::new();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let user = User::answering_when(
        &home,
        &[("yes", Some("first-pw")), ("yes", Some("second-pw"))],
        release_rx,
    );
    let first = home.bus.connect();
    let second = home.bus.connect();
    let done1 = start_create_collection(&first, "Work", "");
    let done2 = start_create_collection(&second, "Work", "");
    wait_until("both create prompts open", || user.asked().len() == 2);

    release_tx.send(()).unwrap();
    let (dismissed1, created1) = done1
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("first create completed");
    assert!(!dismissed1);
    let path1 = OwnedObjectPath::try_from(created1).unwrap();
    let session = plain_session(&first);
    create_item(
        &first,
        path1.as_str(),
        &session,
        "Token",
        &[("tag", "kept")],
        b"super-secret",
    )
    .unwrap();

    release_tx.send(()).unwrap();
    let (dismissed2, created2) = done2
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("second create completed");
    assert!(!dismissed2);
    let path2 = OwnedObjectPath::try_from(created2).unwrap();
    assert_ne!(path1.as_str(), path2.as_str());

    let listed = collection_paths(&first);
    let unique: std::collections::BTreeSet<&str> = listed.iter().map(String::as_str).collect();
    assert_eq!(
        listed.len(),
        unique.len(),
        "duplicate collections: {listed:?}"
    );
    let (unlocked, _) = search(&first, &[("tag", "kept")]);
    assert_eq!(unlocked.len(), 1, "first collection secret was lost");
}

#[test]
fn create_collection_default_does_not_clobber_concurrent_login() {
    let mut home = Home::new();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let user = User::answering_when(&home, &[("yes", Some("prompt-pw"))], release_rx);
    let connection = home.bus.connect();
    let done = start_create_collection(&connection, "Login", "default");
    wait_until("create prompt open", || user.asked().len() == 1);

    assert_eq!(home.login("pam-pw"), control::DONE);
    home.secret_tool(&["store", "--label=Note", "user", "pam"], "from-pam");

    release_tx.send(()).unwrap();
    let (dismissed, _) = done
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("prompt completed");
    assert!(dismissed, "stale default creation must not overwrite login");

    let listed = collection_paths(&connection);
    assert_eq!(
        listed.iter().filter(|path| path.as_str() == LOGIN).count(),
        1,
        "duplicate login collection: {listed:?}"
    );
    home.restart();
    assert_eq!(home.login("pam-pw"), control::DONE);
    assert_eq!(home.secret_tool(&["lookup", "user", "pam"], ""), "from-pam");
}
