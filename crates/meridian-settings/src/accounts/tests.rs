use std::sync::{Arc, Mutex};

use super::*;

#[derive(Clone)]
struct AccountsState {
    uid: u64,
    created: Vec<String>,
    deleted: Vec<(i64, bool)>,
    password_error: Option<String>,
    delete_error: Option<String>,
}

struct FakeAccounts(Arc<Mutex<AccountsState>>);

#[zbus::interface(name = "org.freedesktop.Accounts")]
impl FakeAccounts {
    fn create_user(&self, login: &str, name: &str, kind: i32) -> OwnedObjectPath {
        let _ = (name, kind);
        let mut state = self.0.lock().expect("accounts state");
        state.created.push(login.to_owned());
        let path = format!("/org/freedesktop/Accounts/User{}", state.uid);
        OwnedObjectPath::try_from(path).expect("user path")
    }

    fn delete_user(&self, uid: i64, remove_files: bool) -> zbus::fdo::Result<()> {
        let mut state = self.0.lock().expect("accounts state");
        state.deleted.push((uid, remove_files));
        match &state.delete_error {
            Some(reason) => Err(zbus::fdo::Error::Failed(reason.clone())),
            None => Ok(()),
        }
    }
}

struct FakeUser(Arc<Mutex<AccountsState>>);

#[zbus::interface(name = "org.freedesktop.Accounts.User")]
impl FakeUser {
    #[zbus(property)]
    fn uid(&self) -> u64 {
        self.0.lock().expect("accounts state").uid
    }

    fn set_password(&self, hash: &str, hint: &str) -> zbus::fdo::Result<()> {
        let _ = (hash, hint);
        match &self.0.lock().expect("accounts state").password_error {
            Some(reason) => Err(zbus::fdo::Error::Failed(reason.clone())),
            None => Ok(()),
        }
    }
}

fn run_with_fake_accounts<R>(
    password_error: Option<&str>,
    delete_error: Option<&str>,
    body: impl FnOnce(&Connection) -> R,
) -> (R, AccountsState) {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let state = Arc::new(Mutex::new(AccountsState {
        uid: 1005,
        created: Vec::new(),
        deleted: Vec::new(),
        password_error: password_error.map(str::to_owned),
        delete_error: delete_error.map(str::to_owned),
    }));
    let (server, client) = zbus::block_on(async {
        let server = zbus::connection::Builder::address(bus.address())
            .expect("server address")
            .serve_at(PATH, FakeAccounts(Arc::clone(&state)))
            .expect("serve accounts")
            .serve_at(
                "/org/freedesktop/Accounts/User1005",
                FakeUser(Arc::clone(&state)),
            )
            .expect("serve user")
            .name(SERVICE)
            .expect("service name")
            .build()
            .await
            .expect("server connection");
        let client = zbus::connection::Builder::address(bus.address())
            .expect("client address")
            .build()
            .await
            .expect("client connection");
        (server, client)
    });
    let outcome = body(&client);
    let recorded = state.lock().expect("accounts state").clone();
    drop(client);
    drop(server);
    drop(bus);
    (outcome, recorded)
}

#[test]
fn a_password_is_hashed_with_a_salt_of_its_own() {
    let first = crypted("kept secret").expect("a hash");
    let second = crypted("kept secret").expect("a hash");
    assert!(first.starts_with('$'), "{first}");
    assert_ne!(first, second, "the same salt twice");
    assert!(!first.contains("kept secret"));
}

#[test]
fn a_login_is_made_from_the_first_word_of_a_name() {
    assert_eq!(login_for("Ada Lovelace"), "ada");
    assert_eq!(login_for("Zoë"), "zo");
    assert_eq!(login_for("2pac"), "_2pac");
    assert!(valid_login("ada"));
    assert!(valid_login("_2pac"));
    assert!(!valid_login("Ada"));
    assert!(!valid_login("-ada"));
    assert!(!valid_login(""));
}

#[test]
fn unhashable_password_fails_before_creating_account() {
    let (outcome, state) = run_with_fake_accounts(None, None, |client| {
        zbus::block_on(add(
            client,
            "ada",
            "Ada Lovelace",
            false,
            Zeroizing::new("bad\0secret".to_owned()),
        ))
    });
    assert!(
        matches!(outcome, Err(AccountError::Unhashed)),
        "{outcome:?}"
    );
    assert!(
        state.created.is_empty(),
        "CreateUser should not be called when password hashing fails: {:?}",
        state.created
    );
}

#[test]
fn failed_set_password_rolls_back_created_account() {
    let (outcome, state) = run_with_fake_accounts(Some("polkit refused"), None, |client| {
        zbus::block_on(add(
            client,
            "ada",
            "Ada Lovelace",
            false,
            Zeroizing::new("kept secret".to_owned()),
        ))
    });
    assert!(
        matches!(&outcome, Err(AccountError::Refused(reason)) if reason == "polkit refused"),
        "{outcome:?}"
    );
    assert_eq!(state.created, vec!["ada"]);
    assert_eq!(state.deleted, vec![(1005, true)]);
}

#[test]
fn failed_rollback_preserves_original_set_password_error() {
    let (outcome, state) =
        run_with_fake_accounts(Some("polkit refused"), Some("delete refused"), |client| {
            zbus::block_on(add(
                client,
                "ada",
                "Ada Lovelace",
                false,
                Zeroizing::new("kept secret".to_owned()),
            ))
        });
    assert!(
        matches!(&outcome, Err(AccountError::Refused(reason)) if reason == "polkit refused"),
        "{outcome:?}"
    );
    assert_eq!(state.created, vec!["ada"]);
    assert_eq!(state.deleted, vec![(1005, true)]);
}

#[test]
fn write_shaped_picture_writes_private_0600_png_without_temp_residue() {
    use std::os::unix::fs::PermissionsExt as _;

    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let dir = tempfile::tempdir().unwrap();
    let target_dir = dir.path().join("meridian-settings");
    let pixels = vec![255u8; 4 * 2 * 4];
    let path = write_shaped_picture_in(&target_dir, 4, 2, &pixels).unwrap();

    assert_eq!(
        std::fs::metadata(&target_dir).unwrap().permissions().mode() & 0o777,
        0o700,
        "avatar directory must be created with 0o700 permissions"
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600,
        "cropped avatar must be written with 0o600 private permissions"
    );
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
    let reader = decoder.read_info().unwrap();
    assert_eq!((reader.info().width, reader.info().height), (2, 2));
    assert_eq!(std::fs::read_dir(&target_dir).unwrap().count(), 1);
}
