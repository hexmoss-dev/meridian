//! One request from polkitd to prove who is at the keyboard, on a card of
//! its own. polkitd gets exactly one answer: the password was accepted, the
//! user gave up, or polkitd withdrew the request itself.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use meridian_loop::bus::{Outbox, Return};
use meridian_toolkit::{
    Insets, Secret, View, Widget, WidgetLayout, avatar, card_list, column, combo_row, expander_row,
    list_row, paint,
};

use crate::{
    helper::{Helper, Said},
    overlay::{
        self, Asking, Button, Card, Field, LIST_RADIUS, Message, PasswordRow, SPACING, TextRow, To,
        button, buttons, heading, password_row, text, text_row, title,
    },
};

const AVATAR: f32 = 64.0;
const ACCOUNTS_ICONS: &str = "/var/lib/AccountsService/icons";

const CANCELLED: &str = "org.freedesktop.PolicyKit1.Error.Cancelled";
const FAILED: &str = "org.freedesktop.PolicyKit1.Error.Failed";

/// Why a request ended unanswered: the D-Bus error polkitd is told, and
/// what with.
pub struct Refusal {
    name: &'static str,
    message: &'static str,
}

impl Refusal {
    pub const WITHDRAWN: Self = Self {
        name: CANCELLED,
        message: "polkitd withdrew the request",
    };
    pub const EXITING: Self = Self {
        name: CANCELLED,
        message: "the authentication agent is exiting",
    };
    const DISMISSED: Self = Self {
        name: CANCELLED,
        message: "the user dismissed the authentication",
    };
    const UNASKED: Self = Self {
        name: FAILED,
        message: "authentication failed before asking anything",
    };
    const UNSUBMITTED: Self = Self {
        name: FAILED,
        message: "authentication ended before a response was submitted",
    };
    const TOO_MANY_REFUSALS: Self = Self {
        name: FAILED,
        message: "authentication failed after too many attempts",
    };
    const NO_HELPER: Self = Self {
        name: FAILED,
        message: "polkit's helper could not be started",
    };
}

/// polkitd's call, answered once the request ends.
pub struct Pending {
    pub call: zbus::Message,
    pub outbox: Outbox,
}

/// What polkitd asked the user to authorize.
pub struct Request {
    pub action: String,
    pub message: String,
    pub details: HashMap<String, String>,
    pub cookie: String,
    pub users: Vec<u32>,
}

const MAX_DETAIL_ROWS: usize = 16;
// Caps failed retries per authentication request so a misbehaving PAM module
// cannot respawn the setuid helper indefinitely.
const MAX_REFUSALS: u32 = 5;

pub struct Authentication {
    message: String,
    details: Vec<(String, String)>,
    cookie: String,
    users: Vec<u32>,
    names: RefCell<Vec<String>>,
    logins: RefCell<Vec<Option<String>>>,
    accounts_loaded: Cell<bool>,
    avatar: RefCell<Option<PathBuf>>,
    invocation: RefCell<Option<Pending>>,
    on_done: Box<dyn Fn()>,
    asking: Asking,
    begun: Cell<bool>,
    helper: RefCell<Option<Helper>>,
    asked: Cell<bool>,
    submitted: Cell<bool>,
    form: RefCell<Form>,
}

#[derive(Default)]
struct Form {
    chosen: usize,
    prompt: Option<String>,
    echo: bool,
    password: Secret,
    status: Option<(String, bool)>,
    focused: bool,
    revealed: bool,
    refusals: u32,
    shown: Option<u64>,
}

impl Authentication {
    /// `invocation` is the call to answer, `on_done` is called once it is;
    /// it is asked on `asking`'s overlay.
    pub fn new(
        request: Request,
        invocation: Pending,
        asking: Asking,
        on_done: impl Fn() + 'static,
    ) -> Rc<Self> {
        let details = detail_rows(&request.action, &request.details);
        let fallback_names: Vec<String> = request
            .users
            .iter()
            .map(|uid| tr!("uid-uid", uid = &uid.to_string()))
            .collect();
        let current = rustix::process::getuid().as_raw();
        let chosen = request
            .users
            .iter()
            .position(|&user| user == current)
            .unwrap_or(0);
        let users_to_resolve = request.users.clone();
        let this = Rc::new(Self {
            message: request.message,
            details,
            cookie: request.cookie,
            users: request.users,
            names: RefCell::new(fallback_names),
            logins: RefCell::new(vec![None; users_to_resolve.len()]),
            accounts_loaded: Cell::new(false),
            avatar: RefCell::new(None),
            invocation: RefCell::new(Some(invocation)),
            on_done: Box::new(on_done),
            asking,
            begun: Cell::default(),
            helper: RefCell::default(),
            asked: Cell::default(),
            submitted: Cell::default(),
            form: RefCell::new(Form {
                chosen,
                ..Form::default()
            }),
        });
        let weak = Rc::downgrade(&this);
        meridian_loop::spawn(async move {
            let resolved = meridian_loop::off_thread(move || resolve_accounts(&users_to_resolve))
                .await
                .ok();
            let Some(auth) = weak.upgrade() else {
                return;
            };
            if let Some((names, logins, avatar)) = resolved {
                *auth.names.borrow_mut() = names;
                *auth.logins.borrow_mut() = logins;
                *auth.avatar.borrow_mut() = avatar;
            }
            auth.accounts_loaded.set(true);
            auth.asking.changed();
            if auth.begun.get() && !auth.is_done() && auth.helper.borrow().is_none() {
                auth.converse();
            }
        });
        this
    }

    pub fn cookie(&self) -> &str {
        &self.cookie
    }

    pub fn is_begun(&self) -> bool {
        self.begun.get()
    }

    pub fn is_done(&self) -> bool {
        self.invocation.borrow().is_none()
    }

    /// Puts the card up and starts asking.
    pub fn begin(self: &Rc<Self>) {
        self.begun.set(true);
        if self.is_done() {
            return;
        }
        let shown = self.asking.show(Rc::clone(self) as Rc<dyn Card>);
        self.form.borrow_mut().shown = Some(shown);
        self.converse();
    }

    pub fn refuse(&self, refusal: &Refusal) {
        self.finish(Err(refusal));
    }

    fn finish(&self, result: Result<(), &Refusal>) {
        let Some(invocation) = self.invocation.take() else {
            return;
        };
        self.helper.replace(None);
        let shown = {
            let mut form = self.form.borrow_mut();
            form.password = Secret::default();
            form.echo = false;
            form.revealed = false;
            form.shown.take()
        };
        if let Some(shown) = shown {
            self.asking.leave(shown);
        }
        let answer = result
            .map(|()| Return::empty())
            .map_err(|refusal| (refusal.name, refusal.message.to_owned()));
        invocation.outbox.reply(&invocation.call, answer);
        (self.on_done)();
    }

    fn converse(self: &Rc<Self>) {
        if !self.accounts_loaded.get() {
            return;
        }
        self.asked.set(false);
        self.submitted.set(false);
        let chosen = self.form.borrow().chosen;
        let user = self.users.get(chosen).copied().unwrap_or(self.users[0]);
        let name = self
            .logins
            .borrow()
            .get(chosen)
            .and_then(Clone::clone)
            .unwrap_or_else(|| user.to_string());
        let weak = Rc::downgrade(self);
        match Helper::start(&name, &self.cookie, move |said| {
            if let Some(this) = weak.upgrade() {
                this.told(said);
            }
        }) {
            Ok(helper) => {
                self.helper.replace(Some(helper));
            }
            Err(error) => {
                tracing::warn!("{error}");
                self.finish(Err(&Refusal::NO_HELPER));
            }
        }
    }

    fn told(self: &Rc<Self>, said: Said) {
        match said {
            Said::Prompt { text, echo } => {
                self.asked.set(true);
                let mut form = self.form.borrow_mut();
                form.prompt = Some(row_title(&text));
                form.echo = echo;
                form.revealed = false;
                form.password = Secret::default();
            }
            Said::Error(text) => self.form.borrow_mut().status = Some((text, true)),
            Said::Info(text) => self.form.borrow_mut().status = Some((text, false)),
            Said::Done(true) => {
                self.finish(Ok(()));
                return;
            }
            Said::Done(false) => {
                self.helper.replace(None);
                // Asking again would only fail the same way, and without a
                // submitted response the user has nothing to change.
                if !self.asked.get() {
                    self.finish(Err(&Refusal::UNASKED));
                    return;
                }
                if !self.submitted.get() {
                    self.finish(Err(&Refusal::UNSUBMITTED));
                    return;
                }
                let refusals = {
                    let mut form = self.form.borrow_mut();
                    if form.status.is_none() {
                        form.status = Some((tr!("sorry-that-didn-t-work-please"), true));
                    }
                    form.refusals = form.refusals.saturating_add(1);
                    form.refusals
                };
                if refusals >= MAX_REFUSALS {
                    self.finish(Err(&Refusal::TOO_MANY_REFUSALS));
                    return;
                }
                self.converse();
            }
        }
        self.asking.changed();
    }

    fn submit(&self) -> bool {
        let helper = self.helper.borrow();
        let Some(helper) = &*helper else {
            return false;
        };
        let mut form = self.form.borrow_mut();
        if form.prompt.is_none() {
            return false;
        }
        if !helper.answer(form.password.as_str()) {
            form.password = Secret::default();
            form.status = Some((tr!("sorry-that-didn-t-work-please"), true));
            return true;
        }
        // Insensitive while PAM checks the password.
        form.prompt = None;
        form.echo = false;
        form.focused = false;
        form.revealed = false;
        form.status = None;
        self.submitted.set(true);
        form.password = Secret::default();
        true
    }

    /// Another of the users chosen: a password typed so far belongs to the
    /// one before, so the conversation starts over for this one.
    fn choose(self: &Rc<Self>, chosen: usize) -> bool {
        {
            let mut form = self.form.borrow_mut();
            if form.chosen == chosen || chosen >= self.users.len() {
                return false;
            }
            form.chosen = chosen;
            form.prompt = None;
            form.echo = false;
            form.revealed = false;
            form.status = None;
            form.password = Secret::default();
        }
        self.helper.replace(None);
        self.converse();
        true
    }
}

impl Card for Authentication {
    fn view(&self, to: To, caps_lock: bool) -> View<Message> {
        let form = self.form.borrow();
        let prompted = form.prompt.is_some();
        let mut card = vec![
            title(tr!("authentication-required")).key("title"),
            text(self.message.clone()).key("message").into(),
        ];
        let mut rows = Vec::new();
        let names = self.names.borrow();
        if let [name] = &names[..] {
            let mut badge = avatar(name, AVATAR).margin(Insets {
                top: SPACING,
                ..Insets::default()
            });
            if let Some(picture) = self.avatar.borrow().as_ref() {
                badge = badge.picture(picture.clone());
            }
            card.push(badge.key("avatar").into());
            card.push(heading(name.clone()).key("name"));
        } else {
            rows.push(
                combo_row(
                    tr!("authenticate-as"),
                    &*names,
                    form.chosen,
                    move |chosen| to.said(overlay::Said::Picked(chosen)),
                )
                .key("users")
                .into(),
            );
        }
        drop(names);
        rows.push(prompt_row(&form, to, caps_lock));
        card.push(
            card_list(rows)
                .on_glass()
                .radius(LIST_RADIUS)
                .margin(Insets {
                    top: SPACING,
                    ..Insets::default()
                })
                .key("rows")
                .into(),
        );
        if !self.details.is_empty() {
            let detail_views: Vec<View<Message>> = self
                .details
                .iter()
                .enumerate()
                .map(|(index, (key, value))| {
                    list_row(key.clone())
                        .subtitle(value.clone())
                        .key(("detail", index))
                        .into()
                })
                .collect();
            card.push(
                card_list([expander_row(tr!("details"), detail_views).key("details")])
                    .on_glass()
                    .radius(LIST_RADIUS)
                    .key("details-card")
                    .into(),
            );
        }
        if let Some((status, error)) = &form.status {
            let status = text(status.clone()).key("status");
            card.push(if *error {
                status.color(paint::ERROR_TEXT).into()
            } else {
                status.into()
            });
        }
        let pressed = |which| to.said(overlay::Said::Pressed(which));
        card.push(
            buttons([
                button(tr!("cancel"), false, true, pressed(Button::Cancel)),
                button(
                    tr!("authenticate"),
                    true,
                    prompted,
                    pressed(Button::Proceed),
                ),
            ])
            .key("buttons"),
        );
        column(card).spacing(SPACING).into()
    }

    fn refusals(&self) -> u32 {
        self.form.borrow().refusals
    }

    fn heard(self: Rc<Self>, said: overlay::Said) -> bool {
        match said {
            overlay::Said::Typed(_, typed) => {
                self.form.borrow_mut().password = typed;
                true
            }
            overlay::Said::Entered(_) | overlay::Said::Pressed(Button::Proceed) => self.submit(),
            overlay::Said::Focused(_, focused) => {
                let mut form = self.form.borrow_mut();
                if form.focused == focused {
                    false
                } else {
                    form.focused = focused;
                    true
                }
            }
            overlay::Said::Revealed(_) => {
                let mut form = self.form.borrow_mut();
                if form.echo {
                    false
                } else {
                    form.revealed = !form.revealed;
                    true
                }
            }
            overlay::Said::Picked(chosen) => self.choose(chosen),
            overlay::Said::Pressed(Button::Cancel | Button::Other) | overlay::Said::Escape => {
                self.finish(Err(&Refusal::DISMISSED));
                false
            }
            overlay::Said::Flipped => false,
        }
    }
}

fn prompt_row(form: &Form, to: To, caps_lock: bool) -> View<Message> {
    let prompt_title = form.prompt.clone().unwrap_or_else(|| tr!("password"));
    let sensitive = form.prompt.is_some();
    if form.echo {
        text_row(
            to,
            &TextRow {
                field: Field::Password,
                title: prompt_title,
                text: form.password.as_str(),
                sensitive,
                autofocus: true,
            },
        )
    } else {
        password_row(
            to,
            &PasswordRow {
                field: Field::Password,
                title: prompt_title,
                text: &form.password,
                focused: form.focused,
                revealed: form.revealed,
                caps_lock,
                sensitive,
                autofocus: true,
            },
        )
    }
}

fn avatar_path_in(icons_dir: &Path, login: &str) -> Option<PathBuf> {
    if login.is_empty() || login.contains('/') || login == "." || login == ".." {
        return None;
    }
    let path = icons_dir.join(login);
    path.is_file().then_some(path)
}

fn resolve_accounts(users: &[u32]) -> (Vec<String>, Vec<Option<String>>, Option<PathBuf>) {
    let mut names = Vec::with_capacity(users.len());
    let mut logins = Vec::with_capacity(users.len());
    for &uid in users {
        if let Some(account) = meridian_desktop::system::account_of(uid) {
            let full = account.full_name();
            let display = if full.is_empty() {
                account.login.clone()
            } else {
                full
            };
            names.push(display);
            logins.push(Some(account.login));
        } else {
            // Translators: an account that has no name, by its number.
            names.push(tr!("uid-uid", uid = &uid.to_string()));
            logins.push(None);
        }
    }
    let avatar = (users.len() == 1)
        .then(|| logins[0].as_deref())
        .flatten()
        .and_then(|login| avatar_path_in(Path::new(ACCOUNTS_ICONS), login));
    (names, logins, avatar)
}

fn row_title(prompt: &str) -> String {
    let title = prompt.trim_end_matches([' ', ':']);
    if title.is_empty() {
        tr!("password")
    } else {
        title.to_owned()
    }
}

fn detail_rows(action: &str, details: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if !action.is_empty() {
        rows.push((tr!("action"), action.to_owned()));
    }
    if let Some(command) = details
        .get("command_line")
        .or_else(|| details.get("program"))
        .filter(|value| !value.is_empty())
    {
        rows.push((tr!("command"), command.clone()));
    }
    let has_command_line = details
        .get("command_line")
        .is_some_and(|value| !value.is_empty());
    let mut extra: Vec<(&String, &String)> = details
        .iter()
        .filter(|(key, value)| {
            !value.is_empty()
                && key.as_str() != "command_line"
                && !key.starts_with("polkit.")
                && (has_command_line || key.as_str() != "program")
        })
        .collect();
    extra.sort_by_key(|(left, _)| *left);
    for (key, value) in extra {
        if rows.len() >= MAX_DETAIL_ROWS {
            break;
        }
        rows.push((key.clone(), value.clone()));
    }
    rows
}

#[cfg(test)]
mod tests;
