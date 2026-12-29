use std::{collections::HashMap, path::PathBuf, process::ExitCode};

use zbus::{
    Connection, OwnedVariant, Variant,
    fdo::{self, DBusProxy, RequestNameFlags},
    message::Header,
    names::{BusName, UniqueName},
    proxy::CacheProperties,
};

use super::{TargetValidator, report_fatal};

const PROGRAM: &str = "org.hexmoss.meridian.Program";
const TOKEN: &str = "activation-token";
const CWD: &str = "cwd";
/// Caps queued D-Bus activations and command-line handoffs awaiting the main
/// loop so runaway callers cannot grow memory without bound.
pub(super) const MAX_PENDING_CALLS: usize = 64;
/// Caps argument and URI counts accepted in one D-Bus call.
pub(super) const MAX_CALL_ITEMS: usize = 1024;
/// Caps individual D-Bus argument, URI, working directory, and token strings.
pub(super) const MAX_CALL_STRING_BYTES: usize = 16 * 1024;

pub(super) enum Served {
    Owner(Connection),
    Running(Connection),
}

pub(super) enum Asked {
    CommandLine(Vec<String>, Option<PathBuf>, Option<String>),
    Activate(Option<String>),
    Open(Vec<String>, Option<String>),
    Action(String, Option<OwnedVariant>, Option<String>),
}

pub(super) fn allows_command_line(
    own_sandboxed: bool,
    own_app_id: Option<&str>,
    caller_sandboxed: bool,
    caller_app_id: Option<&str>,
) -> bool {
    if !caller_sandboxed {
        return true;
    }
    own_sandboxed && own_app_id.is_some() && own_app_id == caller_app_id
}

pub(super) fn validate_call_strings(items: &[String], label: &str) -> fdo::Result<()> {
    if items.len() > MAX_CALL_ITEMS {
        return Err(fdo::Error::InvalidArgs(format!(
            "too many {label}: {} exceeds {MAX_CALL_ITEMS}",
            items.len()
        )));
    }
    if items.iter().any(|item| item.len() > MAX_CALL_STRING_BYTES) {
        return Err(fdo::Error::InvalidArgs(format!(
            "{label} item exceeds {MAX_CALL_STRING_BYTES} bytes"
        )));
    }
    Ok(())
}

pub(super) fn checked_token_in(
    data: &HashMap<String, OwnedVariant>,
) -> fdo::Result<Option<String>> {
    let token = token_in(data);
    if token
        .as_ref()
        .is_some_and(|value| value.len() > MAX_CALL_STRING_BYTES)
    {
        return Err(fdo::Error::InvalidArgs(format!(
            "activation token exceeds {MAX_CALL_STRING_BYTES} bytes"
        )));
    }
    Ok(token)
}

pub(super) fn checked_cwd_in(data: &HashMap<String, OwnedVariant>) -> fdo::Result<Option<PathBuf>> {
    let cwd = cwd_in(data);
    if cwd
        .as_ref()
        .is_some_and(|path| path.as_os_str().len() > MAX_CALL_STRING_BYTES)
    {
        return Err(fdo::Error::InvalidArgs(format!(
            "working directory exceeds {MAX_CALL_STRING_BYTES} bytes"
        )));
    }
    Ok(cwd)
}

pub(super) fn enqueue(asking: &async_channel::Sender<Asked>, asked: Asked) -> fdo::Result<()> {
    asking.try_send(asked).map_err(|error| match error {
        async_channel::TrySendError::Full(_) => {
            fdo::Error::LimitsExceeded("too many pending application calls".to_owned())
        }
        async_channel::TrySendError::Closed(_) => {
            fdo::Error::Failed("application is shutting down".to_owned())
        }
    })
}

pub(super) async fn serve(
    id: &str,
    path: &str,
    asking: async_channel::Sender<Asked>,
    actions: HashMap<String, TargetValidator>,
) -> zbus::Result<Served> {
    let own_pid = std::process::id();
    let (own_sandboxed, own_app_id) = meridian_loop::off_thread(move || {
        (
            meridian_desktop::access::sandboxed(own_pid),
            meridian_desktop::access::app_id(own_pid),
        )
    })
    .await
    .unwrap_or((true, None));
    let bus = meridian_loop::bus::session().await?;
    let objects = bus.object_server();
    objects
        .at(
            path,
            Application {
                asking: asking.clone(),
                actions,
            },
        )
        .await?;
    objects
        .at(
            path,
            CommandLine {
                asking,
                own_sandboxed,
                own_app_id,
            },
        )
        .await?;
    // Not queued, it owns the name or is told another does.
    match bus
        .request_name_with_flags(id, RequestNameFlags::DO_NOT_QUEUE)
        .await
    {
        Ok(_) => Ok(Served::Owner(bus)),
        Err(zbus::Error::NameTaken) => Ok(Served::Running(bus)),
        Err(error) => Err(error),
    }
}

pub(super) fn command_line_options<'a>(
    token: Option<&'a str>,
    cwd: Option<&'a str>,
) -> HashMap<&'static str, Variant<'a>> {
    let mut options = HashMap::new();
    if let Some(token) = token {
        options.insert(TOKEN, Variant::from(token));
    }
    if let Some(cwd) = cwd
        && !cwd.is_empty()
    {
        options.insert(CWD, Variant::from(cwd));
    }
    options
}

pub(super) fn hand_over(
    bus: &Connection,
    id: &str,
    path: &str,
    arguments: &[String],
    cwd: Option<&str>,
    token: Option<&str>,
) -> ExitCode {
    let options = command_line_options(token, cwd);
    let sent = zbus::block_on(bus.call_method(
        Some(id),
        path,
        Some(PROGRAM),
        "CommandLine",
        &(arguments, options),
    ));
    match sent {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            report_fatal(&format!(
                "cannot hand the arguments to {id} running: {error}"
            ));
            ExitCode::FAILURE
        }
    }
}

pub(super) fn token_in(data: &HashMap<String, OwnedVariant>) -> Option<String> {
    [TOKEN, "desktop-startup-id"]
        .iter()
        .find_map(|key| String::try_from(data.get(*key)?.try_clone().ok()?).ok())
}

pub(super) fn cwd_in(data: &HashMap<String, OwnedVariant>) -> Option<PathBuf> {
    let path = String::try_from(data.get(CWD)?.try_clone().ok()?).ok()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

struct Application {
    asking: async_channel::Sender<Asked>,
    actions: HashMap<String, TargetValidator>,
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus deserializes interface arguments by value"
    )]
    fn activate(&self, platform_data: HashMap<String, OwnedVariant>) -> fdo::Result<()> {
        enqueue(
            &self.asking,
            Asked::Activate(checked_token_in(&platform_data)?),
        )
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus deserializes interface arguments by value"
    )]
    fn open(
        &self,
        uris: Vec<String>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> fdo::Result<()> {
        validate_call_strings(&uris, "uris")?;
        let token = checked_token_in(&platform_data)?;
        enqueue(&self.asking, Asked::Open(uris, token))
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus deserializes interface arguments by value"
    )]
    fn activate_action(
        &self,
        action_name: String,
        parameter: Vec<OwnedVariant>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> fdo::Result<()> {
        if parameter.len() > MAX_CALL_ITEMS {
            return Err(fdo::Error::InvalidArgs(format!(
                "too many action parameters: {} exceeds {MAX_CALL_ITEMS}",
                parameter.len()
            )));
        }
        let token = checked_token_in(&platform_data)?;
        let Some(validate) = self.actions.get(&action_name) else {
            return Err(fdo::Error::InvalidArgs(format!(
                "there is no action {action_name}"
            )));
        };
        let target = parameter.into_iter().next();
        if !validate(target.as_ref()) {
            return Err(fdo::Error::InvalidArgs(format!(
                "action {action_name} received an invalid or missing target parameter"
            )));
        }
        enqueue(&self.asking, Asked::Action(action_name, target, token))
    }
}

struct CommandLine {
    asking: async_channel::Sender<Asked>,
    own_sandboxed: bool,
    own_app_id: Option<String>,
}

impl CommandLine {
    async fn verify_caller(&self, connection: &Connection, header: &Header<'_>) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(UniqueName::as_str)
            .filter(|sender| !sender.is_empty())
            .ok_or_else(|| fdo::Error::AccessDenied("missing bus sender".to_owned()))?;
        let name = BusName::try_from(sender)
            .map_err(|error| fdo::Error::AccessDenied(format!("invalid bus sender: {error}")))?;
        let dbus = DBusProxy::builder(connection)
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .map_err(|error| fdo::Error::AccessDenied(format!("cannot verify caller: {error}")))?;
        let pid = dbus
            .get_connection_unix_process_id(name)
            .await
            .map_err(|error| {
                fdo::Error::AccessDenied(format!("cannot identify caller: {error}"))
            })?;
        let (caller_sandboxed, caller_app_id) = meridian_loop::off_thread(move || {
            (
                meridian_desktop::access::sandboxed(pid),
                meridian_desktop::access::app_id(pid),
            )
        })
        .await
        .unwrap_or((true, None));
        if !allows_command_line(
            self.own_sandboxed,
            self.own_app_id.as_deref(),
            caller_sandboxed,
            caller_app_id.as_deref(),
        ) {
            return Err(fdo::Error::AccessDenied(
                "caller is not permitted to invoke CommandLine".to_owned(),
            ));
        }
        Ok(())
    }
}

#[zbus::interface(name = "org.hexmoss.meridian.Program")]
impl CommandLine {
    /// Takes the arguments a second start was given, with the activation
    /// token and working directory it had.
    async fn command_line(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        arguments: Vec<String>,
        options: HashMap<String, OwnedVariant>,
    ) -> fdo::Result<()> {
        self.verify_caller(connection, &header).await?;
        validate_call_strings(&arguments, "arguments")?;
        let token = checked_token_in(&options)?;
        let cwd = checked_cwd_in(&options)?;
        enqueue(&self.asking, Asked::CommandLine(arguments, cwd, token))
    }
}
