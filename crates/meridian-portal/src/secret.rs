//! org.freedesktop.impl.portal.Secret: a secret of each sandboxed app's
//! own, which libsecret in the sandbox keeps the app's passwords under. It
//! is kept in the user's default keyring through the Secret Service, made
//! the first time the app asks, and written to the descriptor the app
//! passed.

use std::{cell::RefCell, io::Write, os::fd::OwnedFd, rc::Rc};

use futures_util::lock::Mutex;
use meridian_services::secret::{self, SecretError};
use zbus::{
    Connection,
    zvariant::{self, OwnedObjectPath},
};
use zeroize::Zeroizing;

use crate::{
    portal::{self, Bus, Call, OBJECT_PATH, Properties, Refusal, Registration, Response, Return},
    request::Request,
};

const NAME: &str = "org.freedesktop.impl.portal.Secret";
const INTERFACE: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.Secret">
    <method name="RetrieveSecret">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="h" name="fd" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
</node>"#;
const VERSION: u32 = 1;

/// The schema of the apps' secrets in the keyring.
pub const SCHEMA: &str = "org.freedesktop.impl.portal.Secret";
const SECRET_LEN: usize = 64;

pub struct Secret {
    _registration: Registration,
}

impl Secret {
    pub fn export(bus: &Bus) -> Result<Self, Refusal> {
        let turn = Rc::new(Mutex::new(()));
        let registration = bus.register(
            OBJECT_PATH,
            (NAME, INTERFACE),
            portal::version(VERSION),
            move |call| {
                let method = call.member();
                if method != "RetrieveSecret" {
                    call.reply(Err(portal::unknown_method(&method)));
                    return;
                }
                meridian_loop::spawn(retrieve(call, Rc::clone(&turn)));
            },
        )?;
        Ok(Self {
            _registration: registration,
        })
    }
}

async fn retrieve(call: Call, turn: Rc<Mutex<()>>) {
    let answer = match call.args::<(OwnedObjectPath, String, zvariant::OwnedFd, Properties)>() {
        Ok((handle, app_id, fd, _)) => {
            answer(call.bus(), handle.as_str(), &app_id, fd.into(), &turn).await
        }
        Err(refused) => Err(refused),
    };
    call.reply(answer);
}

#[derive(Default)]
struct Active {
    session: RefCell<Option<String>>,
    prompt: RefCell<Option<String>>,
}

async fn answer(
    bus: &Bus,
    handle: &str,
    app_id: &str,
    fd: OwnedFd,
    turn: &Mutex<()>,
) -> Result<Return, Refusal> {
    let mut request = Request::export(bus, handle)?;
    let response = if app_id.is_empty() {
        tracing::warn!("a secret asked for without an app id");
        Response::Other
    } else {
        retrieve_secret(bus.connection(), &mut request, app_id, fd, turn).await
    };
    Ok(portal::response(response, portal::Results::new()))
}

async fn retrieve_secret(
    connection: &Connection,
    request: &mut Request,
    app_id: &str,
    fd: OwnedFd,
    turn: &Mutex<()>,
) -> Response {
    // One at a time: two first asks of an app would each make it a
    // secret, the second in place of the one the first handed out.
    let Some(_turn) = request.unless_closed(turn.lock()).await else {
        return Response::Cancelled;
    };
    let active = Active::default();
    let outcome = request
        .unless_closed(secret_for(connection, app_id, &active))
        .await;
    cleanup(connection, &active).await;
    match outcome {
        Some(Ok(secret)) => match hand_over(fd, &secret) {
            Ok(()) => Response::Success,
            Err(error) => {
                tracing::warn!("the secret of {app_id} did not reach it: {error}");
                Response::Other
            }
        },
        Some(Err(error)) => {
            tracing::warn!("no secret for {app_id}: {error}");
            if matches!(error, SecretError::Dismissed) {
                Response::Cancelled
            } else {
                Response::Other
            }
        }
        None => Response::Cancelled,
    }
}

async fn cleanup(connection: &Connection, active: &Active) {
    let prompt = active.prompt.borrow_mut().take();
    let session = active.session.borrow_mut().take();
    if let Some(prompt) = prompt {
        secret::dismiss_prompt(connection, &prompt).await;
    }
    if let Some(session) = session {
        secret::close_session(connection, &session).await;
    }
}

fn hand_over(fd: OwnedFd, secret: &[u8]) -> std::io::Result<()> {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    fcntl_setfl(&fd, fcntl_getfl(&fd)? | OFlags::NONBLOCK)?;
    std::fs::File::from(fd).write_all(secret)
}

async fn secret_for(
    connection: &Connection,
    app_id: &str,
    active: &Active,
) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let session = secret::open_session(connection).await?;
    *active.session.borrow_mut() = Some(session.clone());
    kept_or_made(connection, &session, app_id, &active.prompt).await
}

async fn kept_or_made(
    connection: &Connection,
    session: &str,
    app_id: &str,
    active_prompt: &RefCell<Option<String>>,
) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let collection = secret::default_collection(connection, true, Some(active_prompt))
        .await?
        .ok_or(SecretError::NoKeyring)?;
    secret::unlock(connection, &collection, Some(active_prompt)).await?;
    let attributes = [("xdg:schema", SCHEMA), ("app_id", app_id)];
    let found = secret::search_items(connection, &collection, &attributes).await?;
    if let Some(item) = found.first() {
        let secrets = secret::get_secrets(connection, session, std::slice::from_ref(item)).await?;
        let (_, _, value, _) = secrets
            .into_iter()
            .find(|(path, _)| path == item)
            .map(|(_, secret)| secret)
            .ok_or_else(|| {
                SecretError::Failed("GetSecrets answered without the secret".to_owned())
            })?;
        return Ok(Zeroizing::new(value));
    }
    let mut bytes = Zeroizing::new(vec![0; SECRET_LEN]);
    getrandom::fill(&mut bytes).map_err(|error| SecretError::Failed(error.to_string()))?;
    let label = meridian_locale::tr!("secret-of-app", app = app_id);
    secret::create_item(
        connection,
        &collection,
        session,
        &label,
        &attributes,
        &bytes,
        "application/octet-stream",
        Some(active_prompt),
    )
    .await?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

    use super::*;

    #[test]
    fn a_secret_is_not_waited_on_by_a_pipe_never_read() {
        let (read, write) = rustix::pipe::pipe().expect("a pipe");
        let flags = fcntl_getfl(&write).expect("its flags");
        fcntl_setfl(&write, flags | OFlags::NONBLOCK).expect("it filled at once");
        let mut file = std::fs::File::from(write);
        while file.write(&[0; 4096]).is_ok() {}
        fcntl_setfl(&file, flags).expect("it blocking, as an app hands it");
        let (handed, outcome) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = handed.send(hand_over(file.into(), &[1; 64]).is_ok());
        });
        assert_eq!(
            outcome.recv_timeout(Duration::from_secs(5)),
            Ok(false),
            "the secret was waited on"
        );
        drop(read);
    }
}
