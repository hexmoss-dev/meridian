use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

use zbus::{Connection, connection::Builder, zvariant::OwnedValue};

use super::{PORTAL_PATH, register_host_app_on};

const MOCK_PORTAL: &str = "org.hexmoss.meridian.TestHostRegistry";

struct PrivateBus {
    child: Child,
    address: String,
}

impl PrivateBus {
    fn start() -> Self {
        let mut child = Command::new("dbus-daemon")
            .args([
                "--session",
                "--nofork",
                "--nopidfile",
                "--print-address=1",
                "--address=unix:tmpdir=/tmp",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon starts");
        let stdout = child.stdout.take().expect("dbus-daemon stdout");
        let mut reader = BufReader::new(stdout);
        let mut address = String::new();
        reader
            .read_line(&mut address)
            .expect("reads dbus-daemon address");
        Self {
            child,
            address: address.trim().to_owned(),
        }
    }

    async fn connect(&self) -> Connection {
        Builder::address(self.address.as_str())
            .expect("valid private bus address")
            .build()
            .await
            .expect("connects to private bus")
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct MockRegistry {
    registered: Arc<Mutex<Vec<String>>>,
    fail: bool,
}

#[zbus::interface(name = "org.freedesktop.host.portal.Registry")]
impl MockRegistry {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus::interface deserializes D-Bus arguments by value"
    )]
    fn register(
        &self,
        app_id: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<()> {
        let _ = options;
        if self.fail {
            return Err(zbus::fdo::Error::Failed("app info not found".to_owned()));
        }
        self.registered
            .lock()
            .expect("registered ids lock")
            .push(app_id);
        Ok(())
    }
}

#[test]
fn register_host_app_sends_app_id_and_handles_missing_or_failed_registry() {
    let daemon = PrivateBus::start();
    let registered = Arc::new(Mutex::new(Vec::new()));
    let (ok_registered, empty_skipped, missing_skipped) = zbus::block_on(async {
        let server = daemon.connect().await;
        server
            .object_server()
            .at(
                PORTAL_PATH,
                MockRegistry {
                    registered: Arc::clone(&registered),
                    fail: false,
                },
            )
            .await
            .expect("exports mock host registry");
        server
            .request_name(MOCK_PORTAL)
            .await
            .expect("claims mock portal name");

        let client = daemon.connect().await;
        let ok = register_host_app_on(&client, MOCK_PORTAL, "org.hexmoss.Demo").await;
        let empty = register_host_app_on(&client, MOCK_PORTAL, "").await;
        let missing = register_host_app_on(
            &client,
            "org.hexmoss.meridian.AbsentPortal",
            "org.hexmoss.Demo",
        )
        .await;
        (ok, empty, missing)
    });

    assert!(ok_registered);
    assert!(!empty_skipped);
    assert!(!missing_skipped);
    assert_eq!(
        *registered.lock().expect("registered ids lock"),
        vec!["org.hexmoss.Demo".to_owned()]
    );
}

#[test]
fn register_host_app_returns_false_when_registry_rejects_app_id() {
    let daemon = PrivateBus::start();
    let registered = Arc::new(Mutex::new(Vec::new()));
    let accepted = zbus::block_on(async {
        let server = daemon.connect().await;
        server
            .object_server()
            .at(
                PORTAL_PATH,
                MockRegistry {
                    registered: Arc::clone(&registered),
                    fail: true,
                },
            )
            .await
            .expect("exports failing mock host registry");
        server
            .request_name(MOCK_PORTAL)
            .await
            .expect("claims mock portal name");

        let client = daemon.connect().await;
        register_host_app_on(&client, MOCK_PORTAL, "org.hexmoss.Unknown").await
    });

    assert!(!accepted);
    assert!(registered.lock().expect("registered ids lock").is_empty());
}
