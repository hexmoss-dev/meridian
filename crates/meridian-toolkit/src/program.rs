//! A single-instance desktop application started through [`Program`]:
//! launching it a second time hands command-line arguments to the running
//! instance and brings its window forward.
//!
//! Regular applications implement [`App`] and call [`Program::run`]. Lower-level
//! desktop components implement [`Component`](crate::surface::Component) and
//! call [`Program::run_component`].
//!
//! The running instance owns its application id on the session bus and serves
//! `org.freedesktop.Application` alongside `org.hexmoss.meridian.Program`, whose
//! `CommandLine` method forwards arguments from a second launch.

mod bus;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
};

use zbus::OwnedVariant;

pub use meridian_desktop::Target as OpenTarget;

use self::bus::{Asked, MAX_PENDING_CALLS, Served, hand_over, serve};
#[cfg(test)]
use self::bus::{
    MAX_CALL_ITEMS, MAX_CALL_STRING_BYTES, allows_command_line, checked_cwd_in, checked_token_in,
    command_line_options, cwd_in, enqueue, token_in, validate_call_strings,
};
use crate::{
    about::About,
    app::{Component, Running, Sender},
    display::Display,
    shortcuts::ShortcutSection,
    surface::WindowOptions,
    windowed::{App, Made, Windowed},
};

const SERVICE: &str = "--service";

type OnArguments<M> = Box<dyn Fn(&[String], Option<&Path>) -> Vec<M>>;
type OnOpen<M> = Box<dyn Fn(&[OpenTarget]) -> Vec<M>>;
type OnAction<M> = Box<dyn Fn(Option<OwnedVariant>) -> Option<M>>;
type TargetValidator = fn(Option<&OwnedVariant>) -> bool;

mod sealed {
    use zbus::OwnedVariant;

    pub trait ActionTargetSealed: Sized {
        fn from_dbus_value(value: OwnedVariant) -> Option<Self>;
    }

    macro_rules! impl_action_target {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl ActionTargetSealed for $ty {
                    fn from_dbus_value(value: OwnedVariant) -> Option<Self> {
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

fn accept_any_target(_: Option<&OwnedVariant>) -> bool {
    true
}

fn validate_action_target<T: ActionTarget>(target: Option<&OwnedVariant>) -> bool {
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
    keep_in_background: bool,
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
            keep_in_background: false,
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
    ///
    /// When [`Self::on_open`] is also set, command-line launches deliver
    /// argument messages before open messages. Use [`Self::on_arguments_in`]
    /// to receive the launching working directory alongside raw arguments.
    pub fn on_arguments(mut self, told: impl Fn(&[String]) -> Vec<M> + 'static) -> Self {
        self.arguments = Some(Box::new(move |arguments, _| told(arguments)));
        self
    }

    /// Like [`Self::on_arguments`], also passing the launching process's
    /// working directory when started from the command line (`None` for D-Bus
    /// `Open` and `Activate` calls).
    ///
    /// Combine with [`OpenTarget::of_argument_in`] to parse custom flags
    /// alongside relative paths in one pass. When [`Self::on_open`] is also
    /// set, command-line launches deliver argument messages before open
    /// messages.
    pub fn on_arguments_in(
        mut self,
        told: impl Fn(&[String], Option<&Path>) -> Vec<M> + 'static,
    ) -> Self {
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
    /// ignored; use [`Self::on_arguments`] or [`Self::on_arguments_in`] for
    /// custom flags. When both an argument handler and `on_open` are set,
    /// command-line launches deliver argument messages before open messages.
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

    /// Keeps the running instance in the background when a second launch or
    /// `org.freedesktop.Application::Open` forwards files or URIs to it.
    ///
    /// When `keep` is true, secondary launches with file or URI arguments omit
    /// `XDG_ACTIVATION_TOKEN` during D-Bus handoff, and the primary instance
    /// skips presenting its window (and discards any activation token) for
    /// `CommandLine` and `Open` deliveries that carry files or URIs. Bare
    /// launches without file or URI arguments and `Activate` calls still
    /// present the window normally. The running instance can change this
    /// behavior at runtime via [`Sender::set_keep_in_background`].
    pub fn keep_in_background(mut self, keep: bool) -> Self {
        self.keep_in_background = keep;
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
        let name = self.name.clone().unwrap_or_else(|| self.id.clone());
        let mut about = self.about.clone().unwrap_or_default();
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
        self.start_with_args(launch, &mut io::stdout(), build, outward)
    }

    fn start_with_args<C: Component + 'static>(
        self,
        launch: LaunchArgs,
        output: &mut impl Write,
        build: impl FnOnce(Sender<C::Message>, &Display) -> C + 'static,
        outward: impl FnOnce(&Sender<C::Message>) -> Sender<M>,
    ) -> ExitCode {
        if let Some(exit) = self.handle_cli(&launch, output) {
            return exit;
        }
        let (asking, asked) = async_channel::bounded(MAX_PENDING_CALLS);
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
        let session = SessionContext {
            launch,
            bus,
            asked,
            looping: &mut looping,
            display: &display,
        };
        self.run_session(session, build, outward)
    }

    fn run_session<C: Component + 'static>(
        self,
        session: SessionContext<'_>,
        build: impl FnOnce(Sender<C::Message>, &Display) -> C + 'static,
        outward: impl FnOnce(&Sender<C::Message>) -> Sender<M>,
    ) -> ExitCode {
        let SessionContext {
            launch,
            bus,
            asked,
            looping,
            display,
        } = session;
        let running = MainLoop::default();
        if !crate::portal::sandboxed() && !self.id.is_empty() {
            meridian_loop::spawn(crate::portal::register_host_app(self.id.clone()));
        }
        // Its windows gone with the compositor, it ends, to be started
        // again on the next one.
        display.on_lost(meridian_loop::quit);
        let app = Running::new(display, |sender| build(sender, display));
        let outward_sender = outward(&app.sender());
        outward_sender
            .asks()
            .quit
            .replace(Some(Rc::new(meridian_loop::quit)));
        let keeps_running = self.keeps_running;
        let id = self.id.clone();
        let kept = keeps_running.then(|| running.hold());
        let waiting = self.track_showing(&app, &running, launch.service && bus.is_some());
        let told = Rc::new(self.into_told(app, outward_sender, running.clone()));
        if !launch.service {
            told.start_initial(&launch.arguments, launch.cwd.as_deref(), launch.token);
        }
        let answering = bus
            .is_some()
            .then(|| spawn_answering(&told, asked, waiting));
        if !keeps_running && !launch.service && running.held.get() == 0 {
            tracing::warn!(
                "{id} is exiting immediately because no window is shown and keeps_running() is not set"
            );
        }
        running.run(looping);
        // The component goes with it, before the program ends.
        drop(answering);
        drop(told);
        drop(kept);
        drop(bus);
        ExitCode::SUCCESS
    }

    fn track_showing<C: Component + 'static>(
        &self,
        app: &Running<C>,
        running: &MainLoop,
        wait_for_service: bool,
    ) -> Rc<RefCell<Option<Hold>>> {
        // Started by the bus, it is held until the call it was started for is
        // answered, or until it shows something: a call to another name it
        // serves of its own (a file manager's, say) is answered that way.
        let waiting = Rc::new(RefCell::new(wait_for_service.then(|| running.hold())));
        if !self.keeps_running {
            let held = RefCell::new(None);
            let holding = running.clone();
            let waited = Rc::clone(&waiting);
            app.on_showing(move |showing| {
                held.replace(showing.then(|| holding.hold()));
                if showing {
                    waited.take();
                }
            });
        }
        waiting
    }

    fn into_told<C: Component>(
        self,
        app: Running<C>,
        sender: Sender<M>,
        running: MainLoop,
    ) -> Told<C, M> {
        let actions: HashMap<String, OnAction<M>> = self
            .actions
            .into_iter()
            .map(|(name, (handler, _))| (name, handler))
            .collect();
        Told {
            sender,
            app,
            handlers: Handlers {
                arguments: self.arguments,
                open: self.open,
                started: self.started,
                actions,
            },
            running,
            keep_in_background: self.keep_in_background,
        }
    }

    fn handle_cli(&self, launch: &LaunchArgs, output: &mut impl Write) -> Option<ExitCode> {
        if launch.service {
            return None;
        }
        let text = match cli_action(&launch.arguments)? {
            CliAction::Help => self.format_help(&launch.program),
            CliAction::Version => self.format_version(),
        };
        Some(write_cli_output(output, &text))
    }

    fn display_name(&self) -> &str {
        if let Some(about) = &self.about
            && !about.name.trim().is_empty()
        {
            return about.name.trim();
        }
        if let Some(name) = &self.name
            && !name.trim().is_empty()
        {
            return name.trim();
        }
        &self.id
    }

    fn version_text(&self) -> Option<&str> {
        self.about
            .as_ref()
            .map(|about| about.version.trim())
            .filter(|version| !version.is_empty())
    }

    fn format_version(&self) -> String {
        let name = self.display_name();
        match self.version_text() {
            Some(version) => format!("{name} {version}\n"),
            None => format!("{name}\n"),
        }
    }

    fn format_help(&self, invocation: &str) -> String {
        let mut out = self.format_version();
        if let Some(comments) = self
            .about
            .as_ref()
            .map(|about| about.comments.trim())
            .filter(|comments| !comments.is_empty())
        {
            out.push_str(comments);
            out.push('\n');
        }
        let bin = invocation_name(invocation, &self.id);
        let positional = if self.open.is_some() {
            " [FILE|URI]..."
        } else if self.arguments.is_some() {
            " [ARGS]..."
        } else {
            ""
        };
        out.push_str("\nUsage: ");
        out.push_str(bin);
        out.push_str(" [OPTIONS]");
        out.push_str(positional);
        out.push_str("\n\nOptions:\n  -h, --help     Print help\n  -V, --version  Print version\n");
        out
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
                hand_over_token(
                    self.keep_in_background,
                    &launch.arguments,
                    launch.token.as_deref(),
                ),
            )),
            Err(error) => {
                tracing::warn!("{} runs without one instance kept: {error}", self.id);
                Ok(None)
            }
        }
    }
}

struct SessionContext<'a> {
    launch: LaunchArgs,
    bus: Option<zbus::Connection>,
    asked: async_channel::Receiver<Asked>,
    looping: &'a mut meridian_loop::Loop,
    display: &'a Display,
}

fn spawn_answering<C: Component + 'static, M: Clone + 'static>(
    told: &Rc<Told<C, M>>,
    asked: async_channel::Receiver<Asked>,
    waiting: Rc<RefCell<Option<Hold>>>,
) -> meridian_loop::Task {
    let told = Rc::clone(told);
    meridian_loop::Task::start(async move {
        while let Ok(asked) = asked.recv().await {
            told.answer(asked);
            waiting.take();
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliAction {
    Help,
    Version,
}

fn cli_action(arguments: &[String]) -> Option<CliAction> {
    for arg in arguments {
        if arg == "--" {
            break;
        }
        match arg.as_str() {
            "-h" | "--help" => return Some(CliAction::Help),
            "-V" | "--version" => return Some(CliAction::Version),
            _ => {}
        }
    }
    None
}

fn invocation_name<'a>(invocation: &'a str, fallback: &'a str) -> &'a str {
    Path::new(invocation)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback)
}

fn write_cli_output(output: &mut impl Write, text: &str) -> ExitCode {
    match output
        .write_all(text.as_bytes())
        .and_then(|()| output.flush())
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            report_fatal(&format!("cannot write command-line output: {error}"));
            ExitCode::FAILURE
        }
    }
}

struct LaunchArgs {
    program: String,
    arguments: Vec<String>,
    service: bool,
    cwd: Option<PathBuf>,
    token: Option<String>,
}

impl LaunchArgs {
    fn from_env() -> Self {
        Self::from_iter(std::env::args())
    }

    fn from_iter(args: impl IntoIterator<Item = String>) -> Self {
        let mut iter = args.into_iter();
        let program = iter.next().unwrap_or_default();
        let mut arguments: Vec<String> = iter.collect();
        let service = arguments.first().is_some_and(|first| first == SERVICE);
        if service {
            arguments.remove(0);
        }
        Self {
            program,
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

fn has_open_targets(arguments: &[String]) -> bool {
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
            return true;
        }
    }
    false
}

fn has_open_uris(uris: &[String]) -> bool {
    uris.iter().any(|uri| !uri.is_empty())
}

fn hand_over_token<'a>(
    keep_in_background: bool,
    arguments: &[String],
    token: Option<&'a str>,
) -> Option<&'a str> {
    if keep_in_background && has_open_targets(arguments) {
        None
    } else {
        token
    }
}

fn should_present_command_line(keep_in_background: bool, arguments: &[String]) -> bool {
    !keep_in_background || !has_open_targets(arguments)
}

fn should_present_open(keep_in_background: bool, uris: &[String]) -> bool {
    !keep_in_background || !has_open_uris(uris)
}

fn targets_from_uris(uris: &[String]) -> Vec<OpenTarget> {
    uris.iter()
        .filter(|uri| !uri.is_empty())
        .map(|uri| OpenTarget::of_uri(uri))
        .collect()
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
            messages.extend(told(arguments, cwd));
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
            messages.extend(told(uris, None));
        }
        if let Some(message) = &self.started {
            messages.push(message.clone());
        }
        messages
    }

    fn messages_for_activate(&self) -> Vec<M> {
        let mut messages = Vec::new();
        if let Some(told) = &self.arguments {
            messages.extend(told(&[], None));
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
    keep_in_background: bool,
}

impl<C: Component + 'static, M: Clone + 'static> Told<C, M> {
    fn keep_in_background(&self) -> bool {
        self.sender
            .asks()
            .keep_in_background
            .get()
            .unwrap_or(self.keep_in_background)
    }

    fn answer(&self, asked: Asked) {
        match asked {
            Asked::CommandLine(arguments, cwd, token) => {
                let present = should_present_command_line(self.keep_in_background(), &arguments);
                self.deliver(
                    self.handlers.messages_for_start(&arguments, cwd.as_deref()),
                    token,
                    present,
                );
            }
            Asked::Open(uris, token) => {
                let present = should_present_open(self.keep_in_background(), &uris);
                self.deliver(self.handlers.messages_for_open(&uris), token, present);
            }
            Asked::Activate(token) => {
                self.deliver(self.handlers.messages_for_activate(), token, true);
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

    fn start_initial(&self, arguments: &[String], cwd: Option<&Path>, token: Option<String>) {
        self.deliver(
            self.handlers.messages_for_start(arguments, cwd),
            token,
            true,
        );
    }

    fn deliver(&self, messages: Vec<M>, token: Option<String>, present: bool) {
        for message in messages {
            self.sender.send(message);
        }
        if present {
            self.app.present(token);
        }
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
mod tests;
