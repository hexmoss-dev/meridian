//! One per session. Run without options it locks at once and exits once
//! unlocked; with --daemon it stays, turns the displays off when the
//! session has been idle for as long as the session settings say, and locks
//! a while after that, before the machine sleeps, as another terminal is
//! switched to, and when logind asks. It suspends the machine once the
//! session has been idle as long as Meridian's power settings say for
//! the battery or the plug it runs on, and nothing plays. A tablet sleeps
//! soon after its screen goes dark, as long as nothing plays
//! and no window keeps the session awake, and again after a wake that
//! leaves it dark.
//! Either way a second invocation hands its request to the first and waits
//! for the unlock.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use futures_util::StreamExt as _;
use meridian_config::{
    Device, Group, Store,
    groups::{DeviceSettings, Power, Privacy},
};
use meridian_mpris::Players;
use meridian_toolkit::{Display, surface::Running};
use rustix::time::{ClockId, Timespec, clock_gettime};

use crate::{
    idle::{Idle, Notice, Watch},
    instance::{Answer, InstanceError},
    logind::{self, Logind},
    screen::{self, Message, Screen},
    screensaver::{self, ScreenSaver},
};

const REFUSED: &str = "the compositor refused to lock the session";
/// How long a tablet's screen is dark, and the session
/// unused, before it sleeps: long enough to light it again at once.
const SLEEP_AFTER_DARK: Duration = Duration::from_secs(5);
/// Minimum boottime-minus-monotonic growth that counts as an actual suspend.
const MIN_REAL_SLEEP: Duration = Duration::from_secs(1);
const SLEEP_RETRY_BASE: Duration = Duration::from_secs(30);
const SLEEP_RETRY_MAX: Duration = Duration::from_mins(15);
/// Bounds the wait for displays to report dark before releasing logind's
/// sleep delay lock, staying well under logind's 5 s `InhibitDelayMaxSec`.
const SLEEP_BLANK_WAIT: Duration = Duration::from_secs(2);

const DAEMON_SERVICE: &str = "io.github.meridian_de.Daemon";
const AUDIO_PATH: &str = "/io/github/meridian_de/Audio";
const AUDIO_INTERFACE: &str = "io.github.meridian_de.Audio";

#[derive(Default)]
struct SleepPrep {
    pending: bool,
    waiting_lock: bool,
    waiting_blank: bool,
}

impl SleepPrep {
    fn begin(&mut self, wait_lock: bool, wait_blank: bool) -> bool {
        self.pending = true;
        self.waiting_lock = wait_lock;
        self.waiting_blank = wait_blank;
        self.take_ready()
    }

    fn lock_done(&mut self) -> bool {
        self.waiting_lock = false;
        self.take_ready()
    }

    fn blank_done(&mut self) -> bool {
        self.waiting_blank = false;
        self.take_ready()
    }

    fn woke(&mut self) {
        self.pending = false;
        self.waiting_lock = false;
        self.waiting_blank = false;
    }

    fn take_ready(&mut self) -> bool {
        if self.pending && !self.waiting_lock && !self.waiting_blank {
            self.pending = false;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
struct SleepBackoff {
    asleep_before: Option<Duration>,
    failures: u32,
}

impl SleepBackoff {
    fn begin(&mut self, asleep: Duration) {
        self.asleep_before = Some(asleep);
    }

    fn woke(&mut self, asleep: Duration) -> (Duration, bool) {
        let Some(before) = self.asleep_before.take() else {
            return (self.next_delay(), false);
        };
        if asleep.saturating_sub(before) >= MIN_REAL_SLEEP {
            self.failures = 0;
            return (SLEEP_AFTER_DARK, false);
        }
        self.failures = self.failures.saturating_add(1);
        (self.next_delay(), true)
    }

    fn reset(&mut self) {
        self.asleep_before = None;
        self.failures = 0;
    }

    fn failures(&self) -> u32 {
        self.failures
    }

    fn next_delay(&self) -> Duration {
        if self.failures == 0 {
            SLEEP_AFTER_DARK
        } else {
            let shift = (self.failures - 1).min(10);
            SLEEP_RETRY_BASE
                .saturating_mul(1_u32 << shift)
                .min(SLEEP_RETRY_MAX)
        }
    }
}

fn timespec_duration(time: Timespec) -> Duration {
    Duration::new(
        time.tv_sec.unsigned_abs(),
        time.tv_nsec.unsigned_abs() as u32,
    )
}

fn asleep_now() -> Duration {
    // Read boottime first so a pause between reads never invents sleep time.
    let boot = timespec_duration(clock_gettime(ClockId::Boottime));
    let mono = timespec_duration(clock_gettime(ClockId::Monotonic));
    boot.saturating_sub(mono)
}

pub struct Locker {
    bus: Option<zbus::Connection>,
    screen: RefCell<Option<Running<Screen>>>,
    daemon: RefCell<Option<Daemon>>,
    waiting: RefCell<Vec<Option<async_channel::Sender<Answer>>>>,
    locked: Cell<bool>,
    sleep_prep: RefCell<SleepPrep>,
    sleep_blank_wait: RefCell<Option<meridian_loop::Source>>,
    exit_status: Cell<i32>,
}

struct Daemon {
    power: RefCell<Power>,
    device: Cell<Device>,
    on_battery: Cell<bool>,
    _following_power: meridian_loop::Task,
    audio_active: Cell<bool>,
    _following_audio: meridian_loop::Task,
    idle: Option<Rc<Idle>>,
    suspend_due: Cell<bool>,
    suspending: Cell<bool>,
    retry_suspend: Cell<bool>,
    /// Every display is dark, and has been for [`SLEEP_AFTER_DARK`] since
    /// it went or the machine woke; the wait for that.
    dark: Cell<bool>,
    dark_long: Cell<bool>,
    dark_wait: RefCell<Option<meridian_loop::Source>>,
    dark_lock_wait: RefCell<Option<meridian_loop::Source>>,
    sleep_backoff: RefCell<SleepBackoff>,
    unused: Cell<bool>,
    players: Rc<Players>,
    logind: RefCell<Option<Rc<Logind>>>,
    screensaver: Option<ScreenSaver>,
}

impl Locker {
    pub fn new(display: &Display, bus: Option<zbus::Connection>) -> Rc<Self> {
        let locker = Rc::new(Self {
            bus,
            screen: RefCell::default(),
            daemon: RefCell::default(),
            waiting: RefCell::default(),
            locked: Cell::new(false),
            sleep_prep: RefCell::default(),
            sleep_blank_wait: RefCell::default(),
            exit_status: Cell::new(0),
        });
        let (on_locked, on_ended, on_blank) = (
            Rc::downgrade(&locker),
            Rc::downgrade(&locker),
            Rc::downgrade(&locker),
        );
        let handlers = screen::Handlers {
            locked: Box::new(move || with(&on_locked, Self::on_locked)),
            ended: Box::new(move |failed| with(&on_ended, |locker| locker.on_ended(failed))),
            blank: Box::new(move || with(&on_blank, Self::blank)),
        };
        let screen = Running::new(display, |sender| Screen::new(display, sender, handlers));
        locker.screen.replace(Some(screen));
        locker
    }

    pub fn exit_status(&self) -> i32 {
        self.exit_status.get()
    }

    /// Locks, telling `told` how it went once it is over.
    pub fn lock_for(&self, told: Option<async_channel::Sender<Answer>>) {
        self.waiting.borrow_mut().push(told);
        self.lock();
    }

    /// Stays as the daemon, unless it is one already.
    pub fn become_daemon(self: &Rc<Self>) -> Answer {
        if self.daemon.borrow().is_some() {
            return Err(InstanceError::AlreadyRunning);
        }
        self.start_daemon();
        Ok(())
    }

    fn send_screen(&self, message: Message) {
        if let Some(screen) = self.screen.borrow().as_ref() {
            screen.sender().send(message);
        }
    }

    fn lock(&self) {
        self.send_screen(Message::Lock);
    }

    fn lock_immediate(&self) {
        self.send_screen(Message::LockImmediate);
    }

    fn set_sleeping(&self, sleeping: bool) {
        self.send_screen(Message::Sleeping(sleeping));
    }

    fn unlock(&self) {
        self.send_screen(Message::Unlock);
    }

    pub fn start_daemon(self: &Rc<Self>) {
        self.follow_files();
        let following_power = meridian_loop::Task::start(follow_battery(Rc::downgrade(self)));
        let following_audio =
            meridian_loop::Task::start(follow_audio(self.bus.clone(), Rc::downgrade(self)));
        let weak = Rc::downgrade(self);
        let idle = Idle::connect(move |notice| with_rc(&weak, |locker| locker.on_idle(notice)));
        if !idle.as_ref().is_some_and(|idle| idle.notifies()) {
            tracing::warn!(
                "the compositor offers no idle notifications, so the session never locks when idle"
            );
        }
        if !idle.as_ref().is_some_and(|idle| idle.powers()) {
            tracing::warn!("the compositor cannot turn displays off, so they stay on when idle");
        }
        let weak = Rc::downgrade(self);
        let players = Players::watch(move || {
            with_rc(&weak, Self::retry_pending_suspend);
        });
        let weak = Rc::downgrade(self);
        let screensaver = self.bus.clone().map(|bus| {
            ScreenSaver::start(bus, self.locked.get(), move |event| {
                with(&weak, |locker| match event {
                    screensaver::Event::Inhibited(on) => locker.set_inhibited(on),
                    screensaver::Event::Lock => locker.lock(),
                    screensaver::Event::Activity => meridian_control::tell("activity"),
                });
            })
        });
        self.daemon.replace(Some(Daemon {
            power: RefCell::new(Store::desktop().get()),
            device: Cell::new(meridian_device::current()),
            on_battery: Cell::new(false),
            _following_power: following_power,
            audio_active: Cell::new(false),
            _following_audio: following_audio,
            idle,
            suspend_due: Cell::new(false),
            suspending: Cell::new(false),
            retry_suspend: Cell::new(false),
            dark: Cell::new(false),
            dark_long: Cell::new(false),
            dark_wait: RefCell::default(),
            dark_lock_wait: RefCell::default(),
            sleep_backoff: RefCell::default(),
            unused: Cell::new(false),
            players,
            logind: RefCell::default(),
            screensaver,
        }));
        self.take_up_logind();
        self.update_idle_timeout();
        self.update_suspend_timeout();
    }

    fn follow_files(self: &Rc<Self>) {
        const FOLLOWED: [&str; 3] = [Power::NAME, Privacy::NAME, DeviceSettings::NAME];
        let weak = Rc::downgrade(self);
        let following = meridian_loop::follow(&Store::desktop(), &FOLLOWED, move |changed| {
            if changed.iter().any(|name| name == Power::NAME) {
                with(&weak, Self::reread_power);
            }
            if changed.iter().any(|name| name == Privacy::NAME) {
                with(&weak, Self::update_idle_timeout);
            }
            if changed.iter().any(|name| name == DeviceSettings::NAME) {
                with_rc(&weak, Self::reread_device);
            }
        });
        if let Some(following) = following {
            following.keep();
        }
    }

    fn reread_power(&self) {
        let power = Store::desktop().get::<Power>();
        let changed = {
            let daemon = self.daemon.borrow();
            let Some(daemon) = daemon.as_ref() else {
                return;
            };
            let old = daemon.power.replace(power.clone());
            (old.idle_suspend_on_battery, old.idle_suspend_plugged_in)
                != (power.idle_suspend_on_battery, power.idle_suspend_plugged_in)
        };
        if changed {
            self.update_suspend_timeout();
        }
        self.update_idle_timeout();
    }

    fn reread_device(self: &Rc<Self>) {
        meridian_device::forget();
        let device = meridian_device::current();
        let changed = (self.daemon.borrow().as_ref())
            .is_some_and(|daemon| daemon.device.replace(device) != device);
        if changed {
            self.update_idle_timeout();
            self.update_suspend_timeout();
            self.sleep_when_dark();
        }
    }

    fn take_up_logind(self: &Rc<Self>) {
        let (lock, unlock, left, sleeping, woke, inhibited) = (
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
        );
        let handlers = logind::Handlers {
            lock: Box::new(move || with(&lock, Self::lock)),
            unlock: Box::new(move || with(&unlock, Self::unlock)),
            left: Box::new(move || with(&left, Self::on_left)),
            sleeping: Box::new(move || with_rc(&sleeping, Self::on_sleeping)),
            woke: Box::new(move || with_rc(&woke, Self::on_woke)),
            inhibited_changed: Box::new(move || with_rc(&inhibited, Self::retry_pending_suspend)),
        };
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let Some(logind) = Logind::start(handlers).await else {
                return;
            };
            // The daemon before this one ended with the session locked, as
            // one that crashed does and systemd starts again: the lock goes
            // on.
            let left_locked = logind.locked_hint().await;
            with(&weak, |locker| {
                if locker.locked.get() {
                    logind.set_locked_hint(true);
                }
                locker.with_daemon(|daemon| {
                    daemon.logind.replace(Some(logind));
                });
                if left_locked {
                    locker.lock();
                }
            });
        });
    }

    fn blank(&self) {
        if let Some(idle) = self
            .daemon
            .borrow()
            .as_ref()
            .and_then(|daemon| daemon.idle.as_ref())
        {
            idle.turn_off();
        }
    }

    fn on_idle(self: &Rc<Self>, notice: Notice) {
        let idle = self
            .daemon
            .borrow()
            .as_ref()
            .and_then(|daemon| daemon.idle.clone());
        match notice {
            Notice::Idle(Watch::Lock) => self.lock(),
            Notice::Idle(Watch::Dim) => meridian_control::tell("dim on"),
            Notice::Resumed(Watch::Dim) => meridian_control::tell("dim off"),
            Notice::Idle(Watch::Blank) => {
                if let Some(idle) = idle {
                    idle.turn_off();
                }
            }
            Notice::Resumed(Watch::Blank) => {
                self.reset_sleep_backoff();
                if let Some(idle) = idle {
                    idle.turn_on();
                }
            }
            Notice::Idle(Watch::Suspend) => {
                self.set_suspend_due(true);
                self.suspend_when_quiet();
            }
            Notice::Resumed(Watch::Suspend) => {
                self.reset_sleep_backoff();
                self.set_suspend_due(false);
            }
            Notice::Resumed(Watch::Lock) => {}
            Notice::Idle(Watch::Sleep) => {
                self.with_daemon(|daemon| daemon.unused.set(true));
                self.sleep_when_dark();
            }
            Notice::Resumed(Watch::Sleep) => {
                self.reset_sleep_backoff();
                self.with_daemon(|daemon| daemon.unused.set(false));
            }
            Notice::Dark(dark) => {
                self.with_daemon(|daemon| daemon.dark.set(dark));
                if dark {
                    self.on_sleep_blank_done();
                } else {
                    self.reset_sleep_backoff();
                }
                self.wait_in_the_dark();
            }
        }
    }

    fn with_daemon(&self, act: impl FnOnce(&Daemon)) {
        if let Some(daemon) = self.daemon.borrow().as_ref() {
            act(daemon);
        }
    }

    fn reset_sleep_backoff(&self) {
        self.with_daemon(|daemon| daemon.sleep_backoff.borrow_mut().reset());
    }

    fn wait_in_the_dark(self: &Rc<Self>) {
        let delay = self
            .daemon
            .borrow()
            .as_ref()
            .map_or(SLEEP_AFTER_DARK, |daemon| {
                daemon.sleep_backoff.borrow().next_delay()
            });
        self.wait_in_the_dark_after(delay);
    }

    fn wait_in_the_dark_after(self: &Rc<Self>, delay: Duration) {
        let privacy = self.privacy();
        let locked = self.locked.get();
        let weak = Rc::downgrade(self);
        self.with_daemon(|daemon| {
            daemon.dark_long.set(false);
            daemon.dark_wait.take();
            daemon.dark_lock_wait.take();
            if !daemon.dark.get() {
                return;
            }
            let wait = meridian_loop::after(delay, move || {
                with_rc(&weak, |locker| {
                    locker.with_daemon(|daemon| {
                        daemon.dark_wait.take();
                        daemon.dark_long.set(true);
                    });
                    locker.sleep_when_dark();
                });
            });
            daemon.dark_wait.replace(Some(wait));
            if daemon.device.get().handheld() && privacy.automatic_screen_lock && !locked {
                let lock_delay = Duration::from_secs(u64::from(privacy.lock_delay));
                self.arm_dark_lock_wait(daemon, lock_delay);
            }
        });
    }

    fn retry_pending_suspend(self: &Rc<Self>) {
        self.suspend_when_quiet();
        self.sleep_when_dark();
    }

    fn arm_dark_lock_wait(self: &Rc<Self>, daemon: &Daemon, delay: std::time::Duration) {
        let weak = Rc::downgrade(self);
        let wait = meridian_loop::after(delay, move || {
            with_rc(&weak, |locker| {
                locker.with_daemon(|daemon| {
                    daemon.dark_lock_wait.take();
                });
                let still_dark = locker
                    .daemon
                    .borrow()
                    .as_ref()
                    .is_some_and(|daemon| daemon.dark.get());
                if still_dark && locker.lock_enabled() && !locker.locked.get() {
                    locker.lock();
                }
            });
        });
        daemon.dark_lock_wait.replace(Some(wait));
    }

    fn sleep_when_dark(self: &Rc<Self>) {
        self.suspend_while(
            |daemon| {
                daemon.device.get().handheld()
                    && daemon.dark_long.get()
                    && daemon.unused.get()
                    && !audio_playing(daemon)
            },
            |daemon| daemon.dark_long.set(false),
        );
    }

    fn suspend_while(self: &Rc<Self>, due: fn(&Daemon) -> bool, asked: fn(&Daemon)) {
        let due_now = move |locker: &Self| locker.daemon.borrow().as_ref().is_some_and(due);
        if !due_now(self) {
            return;
        }
        let already_in_flight = self.daemon.borrow().as_ref().is_some_and(|daemon| {
            if daemon.suspending.get() {
                daemon.retry_suspend.set(true);
                true
            } else {
                false
            }
        });
        if already_in_flight {
            return;
        }
        let Some(logind) = self.logind() else {
            return;
        };
        self.with_daemon(|daemon| {
            daemon.suspending.set(true);
            daemon.retry_suspend.set(false);
        });
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let allowed = logind.may_suspend().await;
            let still_due = allowed && weak.upgrade().is_some_and(|locker| due_now(&locker));
            let suspended = if still_due {
                logind.try_suspend().await
            } else {
                false
            };
            with_rc(&weak, |locker| {
                let mut retry = false;
                locker.with_daemon(|daemon| {
                    daemon.suspending.set(false);
                    if suspended {
                        asked(daemon);
                    } else {
                        retry = daemon.retry_suspend.replace(false);
                    }
                });
                if retry {
                    locker.retry_pending_suspend();
                }
            });
        });
    }

    fn on_woke(self: &Rc<Self>) {
        self.sleep_prep.borrow_mut().woke();
        self.sleep_blank_wait.take();
        self.set_sleeping(false);
        let asleep = asleep_now();
        let (delay, failures, backed_off, handheld) =
            self.daemon
                .borrow()
                .as_ref()
                .map_or((SLEEP_AFTER_DARK, 0, false, false), |daemon| {
                    let mut backoff = daemon.sleep_backoff.borrow_mut();
                    let (delay, backed_off) = backoff.woke(asleep);
                    (
                        delay,
                        backoff.failures(),
                        backed_off,
                        daemon.device.get().handheld(),
                    )
                });
        if backed_off && handheld {
            tracing::warn!(
                failures,
                delay_secs = delay.as_secs(),
                "suspend returned without sleeping; backing off dark-screen retry"
            );
        }
        self.wait_in_the_dark_after(delay);
    }

    fn set_suspend_due(&self, due: bool) {
        if let Some(daemon) = self.daemon.borrow().as_ref() {
            daemon.suspend_due.set(due);
        }
    }

    fn suspend_when_quiet(self: &Rc<Self>) {
        self.suspend_while(
            |daemon| daemon.suspend_due.get() && !audio_playing(daemon),
            |daemon| daemon.suspend_due.set(false),
        );
    }

    fn update_suspend_timeout(&self) {
        let daemon = self.daemon.borrow();
        let Some(daemon) = daemon.as_ref() else {
            return;
        };
        let delay = if daemon.device.get().handheld() {
            0
        } else {
            let power = daemon.power.borrow();
            if daemon.on_battery.get() {
                power.idle_suspend_on_battery
            } else {
                power.idle_suspend_plugged_in
            }
        };
        if let Some(idle) = &daemon.idle {
            idle.watch(Watch::Suspend, delay.saturating_mul(1000));
        }
    }

    fn privacy(&self) -> Privacy {
        let device = (self.daemon.borrow().as_ref())
            .map_or_else(meridian_device::current, |daemon| daemon.device.get());
        Store::desktop().on(device).get()
    }

    fn lock_enabled(&self) -> bool {
        self.privacy().automatic_screen_lock
    }

    fn logind(&self) -> Option<Rc<Logind>> {
        self.daemon
            .borrow()
            .as_ref()
            .and_then(|daemon| daemon.logind.borrow().clone())
    }

    fn update_idle_timeout(&self) {
        let privacy = self.privacy();
        let daemon = self.daemon.borrow();
        let Some(daemon) = daemon.as_ref() else {
            return;
        };
        let idle_delay = (Store::desktop().on(daemon.device.get()))
            .get::<Power>()
            .blank_screen_delay;
        let (lock_enabled, lock_delay) = (privacy.automatic_screen_lock, privacy.lock_delay);
        if let Some(idle) = &daemon.idle {
            let sleeps = daemon.device.get().handheld();
            idle.watch(
                Watch::Sleep,
                if sleeps {
                    SLEEP_AFTER_DARK.as_millis() as u32
                } else {
                    0
                },
            );
            idle.watch(Watch::Dim, idle_delay.saturating_mul(1000) / 6 * 5);
            idle.watch(Watch::Blank, idle_delay.saturating_mul(1000));
            idle.watch(
                Watch::Lock,
                if lock_enabled && idle_delay > 0 {
                    idle_delay.saturating_add(lock_delay).saturating_mul(1000)
                } else {
                    0
                },
            );
        }
    }

    fn on_left(&self) {
        if Store::desktop().get::<Privacy>().lock_on_switch_away {
            self.lock();
        }
    }

    fn on_sleeping(self: &Rc<Self>) {
        self.set_sleeping(true);
        let asleep = asleep_now();
        self.with_daemon(|daemon| daemon.sleep_backoff.borrow_mut().begin(asleep));
        if self.logind().is_none() {
            return;
        }
        let (already_dark, can_blank) =
            self.daemon
                .borrow()
                .as_ref()
                .map_or((true, false), |daemon| {
                    (
                        daemon.dark.get(),
                        daemon
                            .idle
                            .as_ref()
                            .is_some_and(|idle| idle.powers() && idle.has_outputs()),
                    )
                });
        // Dark before the lock comes, the displays never show it fading in,
        // and only input lights them after the machine wakes.
        self.blank();
        let wait_blank = can_blank && !already_dark;
        let wait_lock = self.lock_enabled() && !self.locked.get();
        let ready = self.sleep_prep.borrow_mut().begin(wait_lock, wait_blank);
        self.sleep_blank_wait.take();
        if ready {
            self.allow_sleep();
            return;
        }
        if wait_blank {
            let weak = Rc::downgrade(self);
            let wait = meridian_loop::after(SLEEP_BLANK_WAIT, move || {
                with(&weak, Self::on_sleep_blank_done);
            });
            self.sleep_blank_wait.replace(Some(wait));
        }
        // Sleep waits until the compositor confirms displays are dark and
        // every output is covered, so the desktop never flashes on resume.
        if wait_lock {
            self.lock_immediate();
        }
    }

    fn on_sleep_blank_done(&self) {
        if self.sleep_prep.borrow_mut().blank_done() {
            self.allow_sleep();
        }
    }

    fn allow_sleep(&self) {
        self.sleep_blank_wait.take();
        if let Some(logind) = self.logind() {
            logind.allow_sleep();
        }
    }

    fn set_inhibited(&self, inhibited: bool) {
        self.with_daemon(|daemon| {
            if let Some(idle) = &daemon.idle {
                idle.set_inhibited(inhibited);
            }
        });
    }

    fn on_locked(&self) {
        self.locked.set(true);
        self.with_daemon(|daemon| {
            daemon.dark_lock_wait.take();
            if let Some(screensaver) = &daemon.screensaver {
                screensaver.set_locked(true);
            }
        });
        if let Some(logind) = self.logind() {
            logind.set_locked_hint(true);
        }
        if self.sleep_prep.borrow_mut().lock_done() {
            self.allow_sleep();
        }
    }

    fn on_ended(&self, failed: bool) {
        self.locked.set(false);
        self.with_daemon(|daemon| {
            daemon.dark_lock_wait.take();
            if let Some(screensaver) = &daemon.screensaver {
                screensaver.set_locked(false);
            }
        });
        if let Some(logind) = self.logind() {
            logind.set_locked_hint(false);
        }
        if self.sleep_prep.borrow_mut().lock_done() {
            self.allow_sleep();
        }
        if failed {
            tracing::warn!("{REFUSED}");
            self.exit_status.set(1);
        }
        let answer = if failed {
            Err(InstanceError::Failed(REFUSED.to_owned()))
        } else {
            Ok(())
        };
        for told in self.waiting.take().into_iter().flatten() {
            let _ = told.try_send(answer.clone());
        }
        if self.daemon.borrow().is_none() {
            meridian_loop::quit();
        }
    }
}

fn audio_playing(daemon: &Daemon) -> bool {
    daemon.audio_active.get() || daemon.players.list().iter().any(|player| player.playing)
}

async fn follow_audio(bus: Option<zbus::Connection>, locker: Weak<Locker>) {
    let bus = match bus {
        Some(bus) => Ok(bus),
        None => meridian_loop::bus::session().await,
    };
    let watched = match bus {
        Ok(bus) => {
            meridian_loop::bus::watch_properties(
                &bus,
                (DAEMON_SERVICE, AUDIO_PATH, AUDIO_INTERFACE),
                false,
            )
            .await
        }
        Err(error) => Err(error),
    };
    let watched = match watched {
        Ok(watched) => watched,
        Err(error) => {
            tracing::debug!("no session audio service to follow for suspend: {error}");
            return;
        }
    };
    let mut watched = std::pin::pin!(watched);
    while let Some(properties) = watched.next().await {
        let active = meridian_loop::bus::get::<bool>(&properties, "Active").unwrap_or(false);
        let Some(locker) = locker.upgrade() else {
            return;
        };
        let changed = (locker.daemon.borrow().as_ref())
            .is_some_and(|daemon| daemon.audio_active.replace(active) != active);
        if changed && !active {
            locker.retry_pending_suspend();
        }
    }
}

async fn follow_battery(locker: Weak<Locker>) {
    let watched = match meridian_loop::bus::system().await {
        Ok(bus) => {
            meridian_loop::bus::watch_properties(
                &bus,
                (
                    "org.freedesktop.UPower",
                    "/org/freedesktop/UPower",
                    "org.freedesktop.UPower",
                ),
                true,
            )
            .await
        }
        Err(error) => Err(error),
    };
    let watched = match watched {
        Ok(watched) => watched,
        Err(error) => {
            tracing::warn!("no UPower to tell battery from plug: {error}");
            return;
        }
    };
    let mut watched = std::pin::pin!(watched);
    while let Some(properties) = watched.next().await {
        let on_battery = meridian_loop::bus::get::<bool>(&properties, "OnBattery").unwrap_or(false);
        let Some(locker) = locker.upgrade() else {
            return;
        };
        let changed = (locker.daemon.borrow().as_ref())
            .is_some_and(|daemon| daemon.on_battery.replace(on_battery) != on_battery);
        if changed {
            locker.update_suspend_timeout();
        }
    }
}

fn with(locker: &Weak<Locker>, act: impl FnOnce(&Locker)) {
    with_rc(locker, |locker| act(locker));
}

fn with_rc(locker: &Weak<Locker>, act: impl FnOnce(&Rc<Locker>)) {
    if let Some(locker) = locker.upgrade() {
        act(&locker);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        MIN_REAL_SLEEP, SLEEP_AFTER_DARK, SLEEP_RETRY_BASE, SLEEP_RETRY_MAX, SleepBackoff,
        SleepPrep,
    };

    #[test]
    fn sleep_backoff_doubles_and_caps_after_failed_suspends() {
        let mut backoff = SleepBackoff::default();
        let mut asleep = Duration::from_secs(10);

        assert_eq!(backoff.woke(asleep), (SLEEP_AFTER_DARK, false));

        let expected = [
            SLEEP_RETRY_BASE,
            SLEEP_RETRY_BASE * 2,
            SLEEP_RETRY_BASE * 4,
            SLEEP_RETRY_BASE * 8,
            SLEEP_RETRY_BASE * 16,
            SLEEP_RETRY_MAX,
            SLEEP_RETRY_MAX,
        ];
        for (attempt, want) in expected.into_iter().enumerate() {
            backoff.begin(asleep);
            asleep += Duration::from_millis(50);
            let (delay, backed_off) = backoff.woke(asleep);
            assert_eq!(delay, want, "attempt {}", attempt + 1);
            assert!(backed_off, "attempt {}", attempt + 1);
            assert_eq!(backoff.failures(), (attempt + 1) as u32);
            assert_eq!(backoff.next_delay(), want);
        }

        backoff.begin(asleep);
        asleep += MIN_REAL_SLEEP;
        assert_eq!(backoff.woke(asleep), (SLEEP_AFTER_DARK, false));
        assert_eq!(backoff.failures(), 0);
        assert_eq!(backoff.next_delay(), SLEEP_AFTER_DARK);
    }

    #[test]
    fn sleep_backoff_resets_on_display_wake_or_activity() {
        let mut backoff = SleepBackoff::default();
        let asleep = Duration::from_secs(20);
        backoff.begin(asleep);
        assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE, true));
        assert_eq!(backoff.next_delay(), SLEEP_RETRY_BASE);

        backoff.reset();
        assert_eq!(backoff.next_delay(), SLEEP_AFTER_DARK);

        backoff.begin(asleep);
        assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE, true));
    }

    #[test]
    fn sleep_backoff_preserves_delay_on_unpaired_wake() {
        let mut backoff = SleepBackoff::default();
        let asleep = Duration::from_secs(30);
        backoff.begin(asleep);
        assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE, true));
        backoff.begin(asleep);
        assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE * 2, true));

        assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE * 2, false));
        assert_eq!(backoff.failures(), 2);
        assert_eq!(backoff.next_delay(), SLEEP_RETRY_BASE * 2);
    }

    #[test]
    fn sleep_prep_waits_for_both_lock_and_blank_in_either_order() {
        let mut prep = SleepPrep::default();
        assert!(!prep.lock_done(), "normal lock does not release sleep");
        assert!(!prep.blank_done(), "normal blank does not release sleep");

        assert!(!prep.begin(true, true));
        assert!(!prep.lock_done());
        assert!(prep.blank_done());
        assert!(!prep.blank_done(), "releasing once clears pending");

        assert!(!prep.begin(true, true));
        assert!(!prep.blank_done());
        assert!(prep.lock_done());
    }

    #[test]
    fn sleep_prep_handles_already_locked_or_already_dark_and_woke() {
        let mut prep = SleepPrep::default();
        assert!(prep.begin(false, false));

        assert!(!prep.begin(false, true));
        assert!(prep.blank_done());

        assert!(!prep.begin(true, true));
        prep.woke();
        assert!(!prep.lock_done());
        assert!(!prep.blank_done());
    }
}
