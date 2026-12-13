//! A single-instance desktop application started through [`Program`]:
//! launching it a second time hands command-line arguments to the running
//! instance and brings its window forward.
//!
//! Regular applications implement [`App`] and call [`Program::run`]. Lower-level
//! desktop components implement [`Component`](crate::surface::Component) and
//! call [`Program::run_component`].
//!
//! The running instance owns its application id on the session bus and serves
//! `org.freedesktop.Application` alongside `io.github.meridian_de.Program`, whose
//! `CommandLine` method forwards arguments from a second launch.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
};

use zbus::{
    fdo::{self, RequestNameFlags},
    zvariant::{OwnedValue, Value},
};

pub use meridian_desktop::Target as OpenTarget;

use crate::{
    about::About,
    app::{Component, Running, Sender},
    display::Display,
    shortcuts::ShortcutSection,
    surface::WindowOptions,
    windowed::{App, Made, Windowed},
};

const SERVICE: &str = "--service";
const PROGRAM: &str = "io.github.meridian_de.Program";
const TOKEN: &str = "activation-token";
const CWD: &str = "cwd";

type OnArguments<M> = Box<dyn Fn(&[String]) -> Vec<M>>;
type OnOpen<M> = Box<dyn Fn(&[OpenTarget]) -> Vec<M>>;
type OnAction<M> = Box<dyn Fn(Option<OwnedValue>) -> Option<M>>;
type TargetValidator = fn(Option<&OwnedValue>) -> bool;

mod sealed {
    use zbus::zvariant::OwnedValue;

    pub trait ActionTargetSealed: Sized {
        fn from_dbus_value(value: OwnedValue) -> Option<Self>;
    }

    macro_rules! impl_action_target {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl ActionTargetSealed for $ty {
                    fn from_dbus_value(value: OwnedValue) -> Option<Self> {
                        Self::try_from(value).ok()
                    }
                }
            )+
        };
    }

    impl_action_target!(String, bool, i32, u32, i64, u64, f64);
}

/// Values accepted as the target parameter of a desktop action registered with
/// [`Program::action_with`].
pub trait ActionTarget: sealed::ActionTargetSealed {}

impl<T: sealed::ActionTargetSealed> ActionTarget for T {}

fn accept_any_target(_: Option<&OwnedValue>) -> bool {
    true
}

fn validate_action_target<T: ActionTarget>(target: Option<&OwnedValue>) -> bool {
    target
        .and_then(|value| value.try_clone().ok())
        .and_then(T::from_dbus_value)
        .is_some()
}

/// A program known to the session by its app id, running its app or
/// component on the main thread for as long as that shows anything.
#[must_use]
pub struct Program<M> {
    id: String,
    arguments: Option<OnArguments<M>>,
    open: Option<OnOpen<M>>,
    started: Option<M>,
    actions: HashMap<String, (OnAction<M>, TargetValidator)>,
    keeps_running: bool,
    multi_instance: bool,
    name: Option<String>,
    size: (u32, u32),
    min_size: (u32, u32),
    max_size: (u32, u32),
    resizable: bool,
    maximized: bool,
    about: Option<About>,
    shortcuts: Vec<ShortcutSection>,
}

impl<M: Clone + 'static> Program<M> {
    /// The program of the app id `id`, as its desktop entry is named.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            arguments: None,
            open: None,
            started: None,
            actions: HashMap::new(),
            keeps_running: false,
            multi_instance: false,
            name: None,
            size: (0, 0),
            min_size: (0, 0),
            max_size: (0, 0),
            resizable: true,
            maximized: false,
            about: None,
            shortcuts: Vec::new(),
        }
    }

    /// The app's name, its main window's title, and the name its about
    /// dialog tells unless [`Self::about`] says another.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// How big the app's main window opens, in logical pixels, until the
    /// compositor or the person sizes it; 0 along an axis for what its
    /// body takes.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }

    /// The least the app's main window can be made, in logical pixels; 0
    /// along an axis for the least its body takes.
    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.min_size = (width, height);
        self
    }

    /// The most the app's main window can be made, in logical pixels; 0 along
    /// an axis leaves that axis unbounded.
    pub fn max_size(mut self, width: u32, height: u32) -> Self {
        self.max_size = (width, height);
        self
    }

    /// Controls whether the app's main window can be resized interactively.
    /// When `false`, both `min_size` and `max_size` lock to the window's
    /// resolved size and maximizing is disabled.
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Opens the app's main window maximized when `maximized` is true.
    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }

    /// What the about dialog of the app's main window tells.
    pub fn about(mut self, about: About) -> Self {
        self.about = Some(about);
        self
    }

    /// The app's own `shortcuts`, listed in its main window's Keyboard
    /// Shortcuts after those every window has; overridden per frame when
    /// [`crate::Body::shortcuts`] is set.
    pub fn shortcuts(mut self, shortcuts: impl IntoIterator<Item = ShortcutSection>) -> Self {
        self.shortcuts = shortcuts.into_iter().collect();
        self
    }

    /// Has the component told what `told` makes of the arguments after the
    /// program's name, each time it is started, the first time too, and of
    /// the files and links it is asked to open when [`Self::on_open`] is not
    /// set.
    pub fn on_arguments(mut self, told: impl Fn(&[String]) -> Vec<M> + 'static) -> Self {
        self.arguments = Some(Box::new(told));
        self
    }

    /// Has the component told what `told` makes of files and URIs opened on
    /// startup, forwarded from a second launch, or delivered through
    /// `org.freedesktop.Application::Open`.
    ///
    /// Relative paths on the command line are resolved against the launching
    /// process's working directory; `file:` URIs decode to
    /// [`OpenTarget::Path`], and other URIs (such as `magnet:` or `https:`)
    /// stay [`OpenTarget::Uri`]. Options beginning with `-` before `--` are
    /// ignored; use [`Self::on_arguments`] for custom flags.
    pub fn on_open(mut self, told: impl Fn(&[OpenTarget]) -> Vec<M> + 'static) -> Self {
        self.open = Some(Box::new(told));
        self
    }

    /// Has the component told `message` each time the program is started,
    /// the first time too, before its first window comes forward: for one
    /// running with no window, to show it.
    pub fn on_started(mut self, message: M) -> Self {
        self.started = Some(message);
        self
    }

    /// Has the component told `message` when the program's action `name`
    /// is asked for, as a notification's button asks for `app.NAME`.
    pub fn action(mut self, name: &str, message: M) -> Self {
        self.actions.insert(
            name.to_owned(),
            (Box::new(move |_| Some(message.clone())), accept_any_target),
        );
        self
    }

    /// Has the component told what `told` makes of the target the
    /// program's action `name` is asked for with, as a notification's
    /// button asks for `app.NAME::TARGET`.
    pub fn action_with<T: ActionTarget>(
        mut self,
        name: &str,
        told: impl Fn(T) -> M + 'static,
    ) -> Self {
        self.actions.insert(
            name.to_owned(),
            (
                Box::new(move |target| T::from_dbus_value(target?).map(&told)),
                validate_action_target::<T>,
            ),
        );
        self
    }

    /// Runs on while its component shows nothing, as one waiting for
    /// calls does, until the display is gone.
    pub fn keeps_running(mut self) -> Self {
        self.keeps_running = true;
        self
    }

    /// Runs each invocation as an independent process without claiming a
    /// single-instance D-Bus name or forwarding arguments to a running instance.
    pub fn multi_instance(mut self) -> Self {
        self.multi_instance = true;
        self
    }

    /// Runs the app `build` makes, given what tells it messages, in its
    /// main window, or hands what the program was started with to the one
    /// already running; what the program exits with. The window closing
    /// ends the program, unless it keeps running.
    pub fn run<A: App<Message = M>>(
        mut self,
        build: impl FnOnce(Sender<M>) -> A + 'static,
    ) -> ExitCode {
        let made = self.made();
        self.start(
            move |sender, display| Windowed::new(&sender, Some(display), made, build),
            Sender::clone,
        )
    }

    /// Runs the app `build` makes, given what tells it messages and the
    /// display it shows on, as [`Program::run`] does: for an app that asks
    /// the display itself, of its outputs or its clipboard.
    pub fn run_on<A: App<Message = M>>(
        mut self,
        build: impl FnOnce(Sender<M>, &Display) -> A + 'static,
    ) -> ExitCode {
        let made = self.made();
        self.start(
            move |sender, display| {
                Windowed::new(&sender, Some(display), made, |sender| {
                    build(sender, display)
                })
            },
            Sender::clone,
        )
    }

    /// Shows the app `build` makes on `display`, its window made as
    /// [`Program::run_on`] makes it, while the thread's loop is turned:
    /// for a test showing an app on a compositor of its own. Nothing is
    /// served on the bus, and nothing the program was started with is
    /// handed to the app.
    pub fn show_on<A: App<Message = M>>(
        mut self,
        display: &Display,
        build: impl FnOnce(Sender<M>, &Display) -> A,
    ) -> Running<Windowed<A>> {
        let made = self.made();
        Running::new(display, |sender| {
            Windowed::new(&sender, Some(display), made, |sender| {
                build(sender, display)
            })
        })
    }

    fn made(&mut self) -> Made {
        let name = self.name.take().unwrap_or_else(|| self.id.clone());
        let mut about = self.about.take().unwrap_or_default();
        if about.name.is_empty() {
            about.name.clone_from(&name);
        }
        if about.icon.is_empty() {
            about.icon.clone_from(&self.id);
        }
        let mut options = WindowOptions {
            title: name,
            app_id: self.id.clone(),
            size: self.size,
            min_size: self.min_size,
            max_size: self.max_size,
            resizable: self.resizable,
            maximized: self.maximized,
            ..WindowOptions::default()
        };
        if options.is_fixed_size() {
            options.maximized = false;
        }
        Made {
            options,
            about,
            shortcuts: std::mem::take(&mut self.shortcuts),
            keeps_running: self.keeps_running,
        }
    }

    /// Runs the component `build` makes, given what tells it messages and
    /// the display it shows on, or hands what the program was started with
    /// to the one already running; what the program exits with.
    pub fn run_component<C: Component<Message = M> + 'static>(
        self,
        build: impl FnOnce(Sender<M>, &Display) -> C + 'static,
    ) -> ExitCode {
        self.start(build, Sender::clone)
    }

    fn start<C: Component + 'static>(
        self,
        build: impl FnOnce(Sender<C::Message>, &Display) -> C + 'static,
        outward: impl FnOnce(&Sender<C::Message>) -> Sender<M>,
    ) -> ExitCode {
        let launch = LaunchArgs::from_env();
        let (asking, asked) = async_channel::unbounded();
        let path = meridian_desktop::launch::object_path(&self.id);
        let validators: HashMap<String, TargetValidator> = self
            .actions
            .iter()
            .map(|(name, (_, validator))| (name.clone(), *validator))
            .collect();
        let bus = match self.acquire_bus(&path, asking, validators, &launch) {
            Ok(bus) => bus,
            Err(exit) => return exit,
        };
        let actions: HashMap<String, OnAction<M>> = self
            .actions
            .into_iter()
            .map(|(name, (handler, _))| (name, handler))
            .collect();
        let mut looping = match meridian_loop::Loop::new() {
            Ok(looping) => looping,
            Err(error) => {
                report_fatal(&format!("cannot run the program's loop: {error}"));
                return ExitCode::FAILURE;
            }
        };
        let display = match Display::connect() {
            Ok(display) => display,
            Err(error) => {
                report_fatal(&format!("cannot show the program's windows: {error}"));
                return ExitCode::FAILURE;
            }
        };
        let running = MainLoop::default();
        // Its windows gone with the compositor, it ends, to be started
        // again on the next one.
        display.on_lost(meridian_loop::quit);
        let app = Running::new(&display, |sender| build(sender, &display));
        let outward_sender = outward(&app.sender());
        outward_sender
            .asks()
            .quit
            .replace(Some(Rc::new(meridian_loop::quit)));
        let kept = self.keeps_running.then(|| running.hold());
        // Started by the bus, it is held until the call it was started for is
        // answered, or until it shows something: a call to another name it
        // serves of its own (a file manager's, say) is answered that way.
        let waiting = Rc::new(RefCell::new(
            (launch.service && bus.is_some()).then(|| running.hold()),
        ));
        if !self.keeps_running {
            let held = RefCell::new(None);
            let holding = running.clone();
            let waited = waiting.clone();
            app.on_showing(move |showing| {
                held.replace(showing.then(|| holding.hold()));
                if showing {
                    waited.take();
                }
            });
        }
        let told = Rc::new(Told {
            sender: outward_sender,
            app,
            handlers: Handlers {
                arguments: self.arguments,
                open: self.open,
                started: self.started,
                actions,
            },
            running: running.clone(),
        });
        if !launch.service {
            told.start(&launch.arguments, launch.cwd.as_deref(), launch.token);
        }
        let answering = bus.is_some().then(|| {
            let told = Rc::clone(&told);
            meridian_loop::Task::start(async move {
                while let Ok(asked) = asked.recv().await {
                    told.answer(asked);
                    waiting.take();
                }
            })
        });
        if !self.keeps_running && !launch.service && running.held.get() == 0 {
            tracing::warn!(
                "{} is exiting immediately because no window is shown and keeps_running() is not set",
                self.id
            );
        }
        running.run(&mut looping);
        // The component goes with it, before the program ends.
        drop(answering);
        drop(told);
        drop(kept);
        drop(bus);
        ExitCode::SUCCESS
    }

    fn acquire_bus(
        &self,
        path: &str,
        asking: async_channel::Sender<Asked>,
        validators: HashMap<String, TargetValidator>,
        launch: &LaunchArgs,
    ) -> Result<Option<zbus::Connection>, ExitCode> {
        if self.multi_instance {
            return Ok(None);
        }
        match zbus::block_on(serve(&self.id, path, asking, validators)) {
            Ok(Served::Owner(bus)) => Ok(Some(bus)),
            Ok(Served::Running(bus)) if launch.service => {
                drop(bus);
                Err(ExitCode::SUCCESS)
            }
            Ok(Served::Running(bus)) => Err(hand_over(
                &bus,
                &self.id,
                path,
                &launch.arguments,
                launch.cwd.as_deref().and_then(|dir| dir.to_str()),
                launch.token.as_deref(),
            )),
            Err(error) => {
                tracing::warn!("{} runs without one instance kept: {error}", self.id);
                Ok(None)
            }
        }
    }
}

struct LaunchArgs {
    arguments: Vec<String>,
    service: bool,
    cwd: Option<PathBuf>,
    token: Option<String>,
}

impl LaunchArgs {
    fn from_env() -> Self {
        let mut arguments: Vec<String> = std::env::args().skip(1).collect();
        let service = arguments.first().is_some_and(|first| first == SERVICE);
        if service {
            arguments.remove(0);
        }
        Self {
            arguments,
            service,
            cwd: std::env::current_dir().ok(),
            token: std::env::var("XDG_ACTIVATION_TOKEN").ok(),
        }
    }
}

fn report_fatal(message: &str) {
    tracing::error!("{message}");
    if !tracing::dispatcher::has_been_set() {
        eprintln!("meridian-toolkit: {message}");
    }
}

enum Served {
    Owner(zbus::Connection),
    Running(zbus::Connection),
}

async fn serve(
    id: &str,
    path: &str,
    asking: async_channel::Sender<Asked>,
    actions: HashMap<String, TargetValidator>,
) -> zbus::Result<Served> {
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
    objects.at(path, CommandLine { asking }).await?;
    // Not queued, it owns the name or is told another does.
    match bus
        .request_name_with_flags(id, RequestNameFlags::DoNotQueue.into())
        .await
    {
        Ok(_) => Ok(Served::Owner(bus)),
        Err(zbus::Error::NameTaken) => Ok(Served::Running(bus)),
        Err(error) => Err(error),
    }
}

fn command_line_options<'a>(
    token: Option<&'a str>,
    cwd: Option<&'a str>,
) -> HashMap<&'static str, Value<'a>> {
    let mut options = HashMap::new();
    if let Some(token) = token {
        options.insert(TOKEN, Value::from(token));
    }
    if let Some(cwd) = cwd
        && !cwd.is_empty()
    {
        options.insert(CWD, Value::from(cwd));
    }
    options
}

fn hand_over(
    bus: &zbus::Connection,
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

enum Asked {
    CommandLine(Vec<String>, Option<PathBuf>, Option<String>),
    Activate(Option<String>),
    Open(Vec<String>, Option<String>),
    Action(String, Option<OwnedValue>, Option<String>),
}

fn token_in(data: &HashMap<String, OwnedValue>) -> Option<String> {
    [TOKEN, "desktop-startup-id"]
        .iter()
        .find_map(|key| String::try_from(data.get(*key)?.try_clone().ok()?).ok())
}

fn cwd_in(data: &HashMap<String, OwnedValue>) -> Option<PathBuf> {
    let path = String::try_from(data.get(CWD)?.try_clone().ok()?).ok()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn targets_from_arguments(arguments: &[String], cwd: Option<&Path>) -> Vec<OpenTarget> {
    let mut targets = Vec::new();
    let mut literal = false;
    for arg in arguments {
        if !literal {
            if arg == "--" {
                literal = true;
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
        }
        if !arg.is_empty() {
            targets.push(OpenTarget::of_argument_in(arg, cwd));
        }
    }
    targets
}

fn targets_from_uris(uris: &[String]) -> Vec<OpenTarget> {
    uris.iter()
        .filter(|uri| !uri.is_empty())
        .map(|uri| OpenTarget::of_uri(uri))
        .collect()
}

struct Application {
    asking: async_channel::Sender<Asked>,
    actions: HashMap<String, TargetValidator>,
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    async fn activate(&self, platform_data: HashMap<String, OwnedValue>) {
        let _ = self
            .asking
            .send(Asked::Activate(token_in(&platform_data)))
            .await;
    }

    async fn open(&self, uris: Vec<String>, platform_data: HashMap<String, OwnedValue>) {
        let token = token_in(&platform_data);
        let _ = self.asking.send(Asked::Open(uris, token)).await;
    }

    async fn activate_action(
        &self,
        action_name: String,
        parameter: Vec<OwnedValue>,
        platform_data: HashMap<String, OwnedValue>,
    ) -> fdo::Result<()> {
        let token = token_in(&platform_data);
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
        let _ = self
            .asking
            .send(Asked::Action(action_name, target, token))
            .await;
        Ok(())
    }
}

struct CommandLine {
    asking: async_channel::Sender<Asked>,
}

#[zbus::interface(name = "io.github.meridian_de.Program")]
impl CommandLine {
    /// Takes the arguments a second start was given, with the activation
    /// token and working directory it had.
    async fn command_line(&self, arguments: Vec<String>, options: HashMap<String, OwnedValue>) {
        let token = token_in(&options);
        let cwd = cwd_in(&options);
        let _ = self
            .asking
            .send(Asked::CommandLine(arguments, cwd, token))
            .await;
    }
}

struct Handlers<M> {
    arguments: Option<OnArguments<M>>,
    open: Option<OnOpen<M>>,
    started: Option<M>,
    actions: HashMap<String, OnAction<M>>,
}

impl<M: Clone> Handlers<M> {
    fn messages_for_start(&self, arguments: &[String], cwd: Option<&Path>) -> Vec<M> {
        let mut messages = Vec::new();
        if let Some(told) = &self.arguments {
            messages.extend(told(arguments));
        }
        if let Some(told) = &self.open {
            let targets = targets_from_arguments(arguments, cwd);
            if !targets.is_empty() {
                messages.extend(told(&targets));
            }
        }
        if let Some(message) = &self.started {
            messages.push(message.clone());
        }
        messages
    }

    fn messages_for_open(&self, uris: &[String]) -> Vec<M> {
        let mut messages = Vec::new();
        if let Some(told) = &self.open {
            let targets = targets_from_uris(uris);
            if !targets.is_empty() {
                messages.extend(told(&targets));
            }
        } else if let Some(told) = &self.arguments {
            messages.extend(told(uris));
        }
        if let Some(message) = &self.started {
            messages.push(message.clone());
        }
        messages
    }

    fn messages_for_activate(&self) -> Vec<M> {
        let mut messages = Vec::new();
        if let Some(told) = &self.arguments {
            messages.extend(told(&[]));
        }
        if let Some(message) = &self.started {
            messages.push(message.clone());
        }
        messages
    }
}

struct Told<C: Component, M> {
    app: Running<C>,
    sender: Sender<M>,
    handlers: Handlers<M>,
    running: MainLoop,
}

impl<C: Component + 'static, M: Clone + 'static> Told<C, M> {
    fn answer(&self, asked: Asked) {
        match asked {
            Asked::CommandLine(arguments, cwd, token) => {
                self.start(&arguments, cwd.as_deref(), token);
            }
            Asked::Open(uris, token) => {
                self.deliver(self.handlers.messages_for_open(&uris), token);
            }
            Asked::Activate(token) => {
                self.deliver(self.handlers.messages_for_activate(), token);
            }
            Asked::Action(name, target, token) => {
                if let Some(message) = self
                    .handlers
                    .actions
                    .get(&name)
                    .and_then(|told| told(target))
                {
                    self.sender.send(message);
                }
                if token.is_some() {
                    self.app.present(token);
                }
                self.hold_until_idle();
            }
        }
    }

    fn start(&self, arguments: &[String], cwd: Option<&Path>, token: Option<String>) {
        self.deliver(self.handlers.messages_for_start(arguments, cwd), token);
    }

    fn deliver(&self, messages: Vec<M>, token: Option<String>) {
        for message in messages {
            self.sender.send(message);
        }
        self.app.present(token);
        self.hold_until_idle();
    }

    fn hold_until_idle(&self) {
        let held = self.running.hold();
        meridian_loop::idle(move || drop(held));
    }
}

#[derive(Clone, Default)]
struct MainLoop {
    held: Rc<Cell<usize>>,
}

struct Hold(MainLoop);

impl MainLoop {
    fn hold(&self) -> Hold {
        self.held.set(self.held.get() + 1);
        Hold(self.clone())
    }

    fn run(&self, looping: &mut meridian_loop::Loop) {
        if self.held.get() > 0
            && let Err(error) = looping.run()
        {
            report_fatal(&format!("the program's loop stopped: {error}"));
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let held = self.0.held.get() - 1;
        self.0.held.set(held);
        if held == 0 {
            meridian_loop::quit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_macro_and_program_made_fill_defaults_and_preserve_overrides() {
        let info = crate::about!();
        assert_eq!(info.name, "");
        assert_eq!(info.icon, "");
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));

        let filled = Program::<()>::new("org.example.Demo")
            .name("Demo App")
            .about(info)
            .made();
        assert_eq!(filled.about.name, "Demo App");
        assert_eq!(filled.about.icon, "org.example.Demo");

        let overridden = Program::<()>::new("org.example.Demo")
            .name("Demo App")
            .about(crate::about!().name("Custom Name").icon("custom-icon"))
            .made();
        assert_eq!(overridden.about.name, "Custom Name");
        assert_eq!(overridden.about.icon, "custom-icon");

        let fallback = Program::<()>::new("org.example.Fallback").made();
        assert_eq!(fallback.about.name, "org.example.Fallback");
        assert_eq!(fallback.about.icon, "org.example.Fallback");
        assert!(fallback.options.resizable);
        assert_eq!(fallback.options.max_size, (0, 0));

        let fixed = Program::<()>::new("org.example.Fixed")
            .size(420, 560)
            .max_size(420, 560)
            .resizable(false)
            .maximized(true)
            .made();
        assert!(!fixed.options.resizable);
        assert_eq!(fixed.options.max_size, (420, 560));
        assert!(!fixed.options.maximized);

        let extra = crate::ExtraWindow::new("tool", "Tool", |_| {
            crate::Body::page(crate::Page::new(crate::empty::<()>()))
        })
        .size(320, 240)
        .max_size(500, 400)
        .resizable(false);
        assert!(!extra.options.resizable);
        assert_eq!(extra.options.max_size, (500, 400));
    }

    #[test]
    fn command_line_options_marshal_token_and_cwd() {
        let raw = command_line_options(Some("tok-123"), Some("/tmp/work"));
        let owned: HashMap<String, OwnedValue> = raw
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_to_owned().expect("owned value")))
            .collect();
        assert_eq!(token_in(&owned).as_deref(), Some("tok-123"));
        assert_eq!(cwd_in(&owned).as_deref(), Some(Path::new("/tmp/work")));

        let empty = command_line_options(None, Some(""));
        let owned_empty: HashMap<String, OwnedValue> = empty
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_to_owned().expect("owned value")))
            .collect();
        assert_eq!(token_in(&owned_empty), None);
        assert_eq!(cwd_in(&owned_empty), None);

        let fallback = HashMap::from([(
            "desktop-startup-id".to_owned(),
            Value::from("startup-456")
                .try_to_owned()
                .expect("owned value"),
        )]);
        assert_eq!(token_in(&fallback).as_deref(), Some("startup-456"));
    }

    #[test]
    fn targets_from_arguments_and_uris_normalize_paths_flags_and_schemes() {
        let args = vec![
            "--verbose".to_owned(),
            "./movie.mkv".to_owned(),
            "file:///tmp/My%20File.torrent".to_owned(),
            "magnet:?xt=urn:btih:0123456789abcdef".to_owned(),
            "--".to_owned(),
            "-leading-dash.txt".to_owned(),
        ];
        let targets = targets_from_arguments(&args, Some(Path::new("/home/user/dl")));
        assert_eq!(
            targets,
            vec![
                OpenTarget::Path(PathBuf::from("/home/user/dl/./movie.mkv")),
                OpenTarget::Path(PathBuf::from("/tmp/My File.torrent")),
                OpenTarget::Uri("magnet:?xt=urn:btih:0123456789abcdef".to_owned()),
                OpenTarget::Path(PathBuf::from("/home/user/dl/-leading-dash.txt")),
            ]
        );

        let uris = vec![
            "file:///tmp/track%201.flac".to_owned(),
            "magnet:?xt=urn:btih:deadbeef".to_owned(),
            String::new(),
        ];
        assert_eq!(
            targets_from_uris(&uris),
            vec![
                OpenTarget::Path(PathBuf::from("/tmp/track 1.flac")),
                OpenTarget::Uri("magnet:?xt=urn:btih:deadbeef".to_owned()),
            ]
        );
    }

    #[test]
    fn handlers_dispatch_open_command_line_and_activate_cleanly() {
        #[derive(Debug, Clone, PartialEq, Eq)]
        enum Msg {
            Args(Vec<String>),
            Open(Vec<OpenTarget>),
            Started,
        }

        let with_open = Handlers {
            arguments: Some(Box::new(|args| vec![Msg::Args(args.to_vec())])),
            open: Some(Box::new(|targets| vec![Msg::Open(targets.to_vec())])),
            started: Some(Msg::Started),
            actions: HashMap::new(),
        };

        assert_eq!(
            with_open.messages_for_open(&[
                "file:///tmp/a%20b.torrent".to_owned(),
                "magnet:?xt=urn:btih:abc".to_owned(),
            ]),
            vec![
                Msg::Open(vec![
                    OpenTarget::Path(PathBuf::from("/tmp/a b.torrent")),
                    OpenTarget::Uri("magnet:?xt=urn:btih:abc".to_owned()),
                ]),
                Msg::Started,
            ]
        );

        assert_eq!(
            with_open.messages_for_start(&["rel.torrent".to_owned()], Some(Path::new("/work"))),
            vec![
                Msg::Args(vec!["rel.torrent".to_owned()]),
                Msg::Open(vec![OpenTarget::Path(PathBuf::from("/work/rel.torrent"))]),
                Msg::Started,
            ]
        );

        assert_eq!(
            with_open.messages_for_activate(),
            vec![Msg::Args(Vec::new()), Msg::Started]
        );

        let args_only = Handlers {
            arguments: Some(Box::new(|args| vec![Msg::Args(args.to_vec())])),
            open: None,
            started: None,
            actions: HashMap::new(),
        };
        assert_eq!(
            args_only.messages_for_open(&["file:///tmp/legacy.txt".to_owned()]),
            vec![Msg::Args(vec!["file:///tmp/legacy.txt".to_owned()])]
        );
    }
}
