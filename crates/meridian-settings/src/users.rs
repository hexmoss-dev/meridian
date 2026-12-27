//! The accounts. The one in use: its picture and name, its password, and
//! the PIN that unlocks the screen in place of the password, which mdm
//! keeps. The others, for administrators: added, removed and made
//! administrators or not. Accounts are the account service's; the password
//! is changed through passwd, and the PIN through mdm, each taking the
//! password.

mod forms;

use meridian_locale::tr;
use std::{path::PathBuf, rc::Rc};

use meridian_dm::pin;
use meridian_toolkit::{
    Answer, Secret, Sender, Spring, View, Widget, WidgetAccess, WidgetInput, WidgetMotion, alert,
    avatar, list_row, section, sections, switch,
};
use zeroize::Zeroizing;

pub use self::forms::Asked;
use self::forms::{
    AccountForm, Asking, Open, PasswordForm, PinForm, account_form, password_form, pin_form,
};
use crate::{
    accounts::{self, Account, AccountError},
    bus,
    passwd::{self, Changed},
    rows::{button_row, row_button, text_row},
    window::{Message as Shown, Page, Ui},
};
use meridian_toolkit::files::{self, Asked as Choose};

const AVATAR: f32 = 48.0;
const SMALL_AVATAR: f32 = 32.0;
const NAME: &str = "users:name";

#[derive(Clone)]
pub enum Message {
    /// Atomic initial snapshot combining `AccountsService` accounts and mdm PIN state.
    Loaded {
        connection: Option<zbus::Connection>,
        accounts: Rc<Vec<Account>>,
        pin: Option<pin::Reply>,
    },
    /// What mdm said of the PIN, none when it could not be asked.
    Known(Option<pin::Reply>),
    Read(zbus::Connection, Rc<Vec<Account>>),
    Ask(Asked),
    Password(Secret),
    Pin(Secret),
    Again(Secret),
    Confirm,
    Close,
    /// What mdm made of the form, none when it could not be asked.
    Answered(Option<pin::Reply>),
    Rename(String),
    ChoosePicture,
    /// The picture chosen, made ready for the account service.
    Picture(PathBuf),
    ForgetPicture,
    /// The account in use given the picture in this file, or none for an
    /// empty path.
    PictureSet(PathBuf),
    ChangePassword,
    Current(Secret),
    New(Secret),
    NewAgain(Secret),
    PasswordChanged(Changed),
    AddAccount,
    FullName(String),
    Login(String),
    MadeAdministrator(bool),
    AccountPassword(Secret),
    AccountAgain(Secret),
    /// An account made an administrator or not, by its path.
    Administrator(String, bool),
    Remove(String),
    /// The account asked about removed, its files too or not.
    RemoveConfirmed(bool),
    /// What the account service said to what it was asked: what to tell,
    /// or why it refused.
    Done(Result<String, AccountError>),
}

enum Kept {
    Reading,
    Unkept,
    Known { length: Option<u8>, left: u8 },
}

struct Users {
    sender: Sender<Shown>,
    user: String,
    connection: Option<zbus::Connection>,
    accounts: Rc<Vec<Account>>,
    loaded: bool,
    picture: Option<PathBuf>,
    kept: Kept,
    open: Option<Open>,
}

impl Drop for Users {
    fn drop(&mut self) {
        if let Some(shown) = self.picture.take()
            && !shown.as_os_str().is_empty()
        {
            let _ = std::fs::remove_file(shown);
        }
    }
}

pub(super) fn told(message: Message) -> Shown {
    Shown::Users(message)
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let user = meridian_desktop::system::user_name();
    let told_read = sender.clone();
    let own = user.clone();
    meridian_loop::spawn(async move {
        let accounts_fut = async {
            let connection = meridian_loop::bus::system().await?;
            let (running, events) = bus::start_follow(&connection, accounts::SERVICE, true).await?;
            let read = if running {
                accounts::read(&connection, &own).await
            } else {
                Vec::new()
            };
            zbus::Result::Ok((connection, running, events, read))
        };
        let pin_fut = async {
            meridian_loop::off_thread(|| pin::ask(&pin::Request::State))
                .await
                .ok()
                .and_then(|res| {
                    res.inspect_err(|error| tracing::debug!("mdm keeps no PIN here: {error}"))
                        .ok()
                })
        };
        let (accounts_res, pin_reply) = futures_util::future::join(accounts_fut, pin_fut).await;
        match accounts_res {
            Ok((connection, running, events, read)) => {
                told_read.send(told(Message::Loaded {
                    connection: Some(connection.clone()),
                    accounts: Rc::new(read),
                    pin: pin_reply,
                }));
                let sender_next = told_read.clone();
                let own_next = own.clone();
                bus::follow_settled(
                    &connection,
                    running,
                    events,
                    bus::SETTLE,
                    &move |conn, up| {
                        let (conn, sender_next, own_next) =
                            (conn.clone(), sender_next.clone(), own_next.clone());
                        meridian_loop::spawn(async move {
                            let read = if up {
                                accounts::read(&conn, &own_next).await
                            } else {
                                Vec::new()
                            };
                            sender_next.send(told(Message::Read(conn, Rc::new(read))));
                        });
                    },
                )
                .await;
            }
            Err(error) => {
                tracing::warn!("{} is not followed: {error}", accounts::SERVICE);
                told_read.send(told(Message::Loaded {
                    connection: None,
                    accounts: Rc::default(),
                    pin: pin_reply,
                }));
            }
        }
    });
    Box::new(Users {
        sender: sender.clone(),
        user,
        connection: None,
        accounts: Rc::default(),
        loaded: false,
        picture: None,
        kept: Kept::Reading,
        open: None,
    })
}

impl Users {
    fn own(&self) -> Option<&Account> {
        self.accounts
            .first()
            .filter(|account| account.login == self.user)
    }

    fn administrator(&self) -> bool {
        self.own().is_some_and(|own| own.administrator)
    }

    fn apply_pin_state(&mut self, reply: Option<&pin::Reply>) {
        self.kept = match reply {
            Some(pin::Reply::State { length, left }) => Kept::Known {
                length: *length,
                left: *left,
            },
            _ => Kept::Unkept,
        };
    }

    fn read_pin(&self) {
        self.ask_pin(pin::Request::State, Message::Known);
    }

    fn ask_pin(&self, request: pin::Request, answered: fn(Option<pin::Reply>) -> Message) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let reply = meridian_loop::off_thread(move || pin::ask(&request))
                .await
                .ok()
                .and_then(|res| {
                    res.inspect_err(|error| tracing::debug!("mdm keeps no PIN here: {error}"))
                        .ok()
                });
            sender.send(told(answered(reply)));
        });
    }

    fn ask_accounts<F>(&self, done: String, asking: impl FnOnce(zbus::Connection) -> F + 'static)
    where
        F: Future<Output = Result<(), AccountError>> + 'static,
    {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let answer = asking(connection).await.map(|()| done);
            sender.send(told(Message::Done(answer)));
        });
    }

    fn confirm_pin(&mut self) {
        let Some(Open::Pin(form)) = self.open.as_mut().filter(|open| match open {
            Open::Pin(form) => form.ready(),
            _ => false,
        }) else {
            return;
        };
        let password = Zeroizing::new(form.password.as_str().to_owned());
        let request = match form.asked {
            Asked::Set => pin::Request::Set {
                password,
                pin: Zeroizing::new(form.pin.as_str().to_owned()),
            },
            Asked::Remove => pin::Request::Remove { password },
        };
        form.asking.waiting = true;
        form.asking.refused = None;
        self.ask_pin(request, Message::Answered);
    }

    fn pin_answered(&mut self, reply: Option<&pin::Reply>) {
        let Some(Open::Pin(form)) = &mut self.open else {
            return;
        };
        form.asking.waiting = false;
        form.asking.refused = Some(match reply {
            Some(pin::Reply::Done) => {
                let done = match form.asked {
                    Asked::Set => tr!("pin-set"),
                    Asked::Remove => tr!("pin-removed"),
                };
                self.open = None;
                self.sender.send(Shown::Toast(done));
                self.read_pin();
                return;
            }
            Some(pin::Reply::WrongPassword) => {
                form.password = Secret::default();
                self.sender.focus(("field", "password"));
                tr!("the-password-is-wrong")
            }
            Some(pin::Reply::Invalid) => tr!("a-pin-is-4-to-12"),
            Some(pin::Reply::Failed { text }) => text.clone(),
            _ => tr!("the-login-manager-did-not-answer"),
        });
    }

    fn confirm(&mut self) {
        match &mut self.open {
            Some(Open::Pin(_)) => self.confirm_pin(),
            Some(Open::Password(form)) if form.ready() => {
                form.asking.waiting = true;
                form.asking.refused = None;
                let current = Zeroizing::new(form.current.as_str().to_owned());
                let new = Zeroizing::new(form.new.as_str().to_owned());
                let sender = self.sender.clone();
                meridian_loop::spawn(async move {
                    let changed = meridian_loop::off_thread(move || passwd::change(&current, &new))
                        .await
                        .unwrap_or_else(|_| {
                            passwd::Changed::Failed(tr!("password-change-stopped"))
                        });
                    sender.send(told(Message::PasswordChanged(changed)));
                });
            }
            Some(Open::Account(form)) if form.ready(&self.accounts) => {
                form.asking.waiting = true;
                form.asking.refused = None;
                let (login, name, administrator) = (
                    form.login(),
                    form.name.trim().to_owned(),
                    form.administrator,
                );
                let password = Zeroizing::new(form.password.as_str().to_owned());
                let done = tr!("name-added", name = &name);
                self.ask_accounts(done, move |connection| async move {
                    accounts::add(&connection, &login, &name, administrator, password).await
                });
            }
            _ => {}
        }
    }

    fn password_changed(&mut self, changed: &Changed) {
        let Some(Open::Password(form)) = &mut self.open else {
            return;
        };
        form.asking.waiting = false;
        form.asking.refused = Some(match changed {
            Changed::Done => {
                self.open = None;
                self.sender.send(Shown::Toast(tr!("password-changed")));
                return;
            }
            Changed::WrongPassword => {
                form.current = Secret::default();
                self.sender.focus(("field", "current"));
                tr!("the-current-password-is-wrong")
            }
            Changed::Refused(reason) => reason.clone(),
            Changed::Failed(text) => text.clone(),
        });
    }

    fn done(&mut self, answer: &Result<String, AccountError>) {
        let asking = match &mut self.open {
            Some(Open::Account(form)) => Some(&mut form.asking),
            _ => None,
        };
        match (answer, asking) {
            (Ok(done), _) => {
                self.open = None;
                self.sender.send(Shown::Toast(done.clone()));
            }
            (Err(refused), Some(asking)) => {
                asking.waiting = false;
                asking.refused = Some(account_error(refused));
            }
            (Err(refused), None) => self.sender.send(Shown::Toast(account_error(refused))),
        }
    }

    fn choose_picture(&self) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let chosen = files::open(
                Choose::new(tr!("choose-a-picture")).filter(tr!("pictures"), ["image/*"]),
            )
            .await;
            let chosen = match chosen {
                Ok(chosen) => chosen.into_iter().next(),
                Err(error) => {
                    tracing::warn!("no picture was chosen: {error}");
                    None
                }
            };
            let Some(chosen) = chosen else {
                return;
            };
            match accounts::shaped_picture(chosen).await {
                Ok(shaped) => sender.send(told(Message::Picture(shaped))),
                Err(error) => sender.send(Shown::Toast(tr!(
                    "the-picture-cannot-be-read-error",
                    error = &error.to_string()
                ))),
            }
        });
    }

    fn set_picture(&self, shaped: Option<PathBuf>) {
        let (Some(connection), Some(path)) = (
            self.connection.clone(),
            self.own().map(|own| own.path.clone()),
        ) else {
            return;
        };
        let done = if shaped.is_some() {
            tr!("picture-changed")
        } else {
            tr!("picture-removed")
        };
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let answer = accounts::set_picture(&connection, &path, shaped.as_deref()).await;
            match &answer {
                Ok(()) => sender.send(told(Message::PictureSet(shaped.unwrap_or_default()))),
                Err(_) => {
                    if let Some(shaped) = shaped {
                        let _ =
                            meridian_loop::off_thread(move || std::fs::remove_file(shaped)).await;
                    }
                }
            }
            sender.send(told(Message::Done(answer.map(|()| done))));
        });
    }

    fn change_account(&mut self, message: &Message) {
        match message {
            Message::Rename(name) => {
                let name = name.trim().to_owned();
                if let Some(path) = self
                    .own()
                    .filter(|own| !name.is_empty() && own.name != name)
                    .map(|own| own.path.clone())
                {
                    self.ask_accounts(tr!("name-changed"), move |connection| async move {
                        accounts::rename(&connection, &path, &name).await
                    });
                }
            }
            Message::Administrator(path, administrator) if self.administrator() => {
                let (path, administrator) = (path.clone(), *administrator);
                let done = if administrator {
                    tr!("made-an-administrator")
                } else {
                    tr!("no-longer-an-administrator")
                };
                self.ask_accounts(done, move |connection| async move {
                    accounts::make_administrator(&connection, &path, administrator).await
                });
            }
            Message::Remove(path) if self.administrator() => {
                if let Some(account) = self
                    .accounts
                    .iter()
                    .skip(1)
                    .find(|account| account.path == *path)
                {
                    self.open = Some(Open::Removing(account.clone()));
                }
            }
            Message::RemoveConfirmed(files_too) => {
                let Some(Open::Removing(account)) = self.open.take() else {
                    return;
                };
                let (uid, files_too) = (account.uid, *files_too);
                let done = tr!("name-removed", name = &account.name);
                self.ask_accounts(done, move |connection| async move {
                    accounts::remove(&connection, uid, files_too).await
                });
            }
            _ => {}
        }
    }

    fn update_form(&mut self, message: &Message) {
        let Some(open) = &mut self.open else {
            return;
        };
        match (open, message) {
            (
                Open::Pin(form),
                Message::Password(text) | Message::Pin(text) | Message::Again(text),
            ) => {
                form.asking.refused = None;
                let field = match message {
                    Message::Password(_) => &mut form.password,
                    Message::Pin(_) => &mut form.pin,
                    _ => &mut form.again,
                };
                field.clone_from(text);
            }
            (
                Open::Password(form),
                Message::Current(text) | Message::New(text) | Message::NewAgain(text),
            ) => {
                form.asking.refused = None;
                let field = match message {
                    Message::Current(_) => &mut form.current,
                    Message::New(_) => &mut form.new,
                    _ => &mut form.again,
                };
                field.clone_from(text);
            }
            (Open::Account(form), message) => {
                form.asking.refused = None;
                match message {
                    Message::FullName(name) => name.clone_into(&mut form.name),
                    Message::Login(login) => form.login = Some(login.clone()),
                    Message::MadeAdministrator(administrator) => {
                        form.administrator = *administrator;
                    }
                    Message::AccountPassword(text) => form.password.clone_from(text),
                    Message::AccountAgain(text) => form.again.clone_from(text),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn pin_rows(&self) -> Vec<View<Shown>> {
        let (length, left) = match self.kept {
            Kept::Reading => return Vec::new(),
            Kept::Unkept => {
                return vec![
                    list_row(tr!("pin"))
                        .subtitle(tr!("meridians-login-manager-keeps-pins-and"))
                        .key("unkept")
                        .into(),
                ];
            }
            Kept::Known { length, left } => (length, left),
        };
        let Some(length) = length else {
            return vec![
                button_row(tr!("set-up-pin"), told(Message::Ask(Asked::Set))).key("set-up"),
            ];
        };
        let about = if left == 0 {
            tr!("too-many-wrong-pins-unlock-with")
        } else {
            tr!("length-digit", length = u32::from(length))
        };
        vec![
            list_row(tr!("pin"))
                .subtitle(about)
                .suffix(row_button(
                    "document-edit-symbolic",
                    &tr!("change-pin-2"),
                    told(Message::Ask(Asked::Set)),
                ))
                .suffix(row_button(
                    "user-trash-symbolic",
                    &tr!("remove-pin"),
                    told(Message::Ask(Asked::Remove)),
                ))
                .key("kept")
                .into(),
        ]
    }

    fn own_rows(&self, ui: &Ui) -> Vec<View<Shown>> {
        let fallback;
        let (name, login, picture) = if let Some(own) = self.own() {
            (
                own.name.as_str(),
                own.login.as_str(),
                self.picture.as_ref().or(own.picture.as_ref()),
            )
        } else {
            fallback = meridian_desktop::system::real_name();
            let name = if fallback.is_empty() || fallback == "Unknown" {
                self.user.as_str()
            } else {
                fallback.as_str()
            };
            (name, self.user.as_str(), None)
        };
        let picture = picture.filter(|picture| !picture.as_os_str().is_empty());
        let shown_login = if name == login { "" } else { login };
        let mut buttons = Vec::new();
        if self.own().is_some() {
            buttons.push(row_button(
                "camera-photo-symbolic",
                &tr!("change-picture"),
                told(Message::ChoosePicture),
            ));
            if picture.is_some() {
                buttons.push(row_button(
                    "user-trash-symbolic",
                    &tr!("remove-picture"),
                    told(Message::ForgetPicture),
                ));
            }
        }
        let mut rows = vec![
            list_row(name.to_owned())
                .subtitle(shown_login.to_owned())
                .prefix(
                    avatar(name, AVATAR)
                        .when_some(picture, |view, path| view.picture(path.as_path())),
                )
                .suffixes(buttons)
                .key("account")
                .into(),
        ];
        if let Some(own) = self.own() {
            rows.push(text_row(ui, NAME, tr!("account-name"), &own.name, |name| {
                told(Message::Rename(name))
            }));
        }
        rows.push(
            button_row(tr!("change-password-2"), told(Message::ChangePassword)).key("password"),
        );
        rows
    }

    fn others(&self) -> View<Shown> {
        let rows: Vec<View<Shown>> = self
            .accounts
            .iter()
            .skip(1)
            .map(|account| {
                let kind = if account.administrator {
                    tr!("administrator")
                } else {
                    tr!("standard")
                };
                let subtitle = if account.name == account.login {
                    kind
                } else {
                    format!("{} · {kind}", account.login)
                };
                let administrator = switch(account.administrator)
                    .accessible_name(tr!("administrator"))
                    .tooltip(tr!("administrator"))
                    .on_press(told(Message::Administrator(
                        account.path.clone(),
                        !account.administrator,
                    )))
                    .key("administrator");
                list_row(account.name.clone())
                    .subtitle(subtitle)
                    .prefix(avatar(&account.name, SMALL_AVATAR).when_some(
                        account.picture.as_deref(),
                        meridian_toolkit::Avatar::picture,
                    ))
                    .suffix(administrator)
                    .suffix(row_button(
                        "user-trash-symbolic",
                        &tr!("remove-account"),
                        told(Message::Remove(account.path.clone())),
                    ))
                    .key(account.path.clone())
            })
            .map(Into::into)
            .collect();
        section(tr!("other-accounts"))
            .suffix(
                row_button(
                    "list-add-symbolic",
                    &tr!("add-account-2"),
                    told(Message::AddAccount),
                )
                .key("add"),
            )
            .rows(rows)
            .fade_transition(Spring::QUICK)
            .key("others")
            .into()
    }
}

impl Page for Users {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Users(message) => message,
            Shown::Escape if self.open.is_some() => &Message::Close,
            _ => return,
        };
        match message {
            Message::Loaded {
                connection,
                accounts,
                pin,
            } => {
                self.connection.clone_from(connection);
                self.accounts = Rc::clone(accounts);
                self.loaded = true;
                self.apply_pin_state(pin.as_ref());
            }
            Message::Known(reply) => self.apply_pin_state(reply.as_ref()),
            Message::Read(connection, accounts) => {
                self.connection = Some(connection.clone());
                self.accounts = Rc::clone(accounts);
                self.loaded = true;
            }
            Message::Ask(asked) => {
                self.open = Some(Open::Pin(PinForm {
                    asked: *asked,
                    password: Secret::default(),
                    pin: Secret::default(),
                    again: Secret::default(),
                    asking: Asking::default(),
                }));
            }
            Message::ChangePassword => self.open = Some(Open::Password(PasswordForm::default())),
            Message::AddAccount if self.administrator() => {
                self.open = Some(Open::Account(AccountForm::default()));
            }
            Message::Confirm => self.confirm(),
            Message::Close => {
                let waiting = match &self.open {
                    Some(Open::Pin(form)) => form.asking.waiting,
                    Some(Open::Password(form)) => form.asking.waiting,
                    Some(Open::Account(form)) => form.asking.waiting,
                    _ => false,
                };
                if !waiting {
                    self.open = None;
                }
            }
            Message::Answered(reply) => self.pin_answered(reply.as_ref()),
            Message::PasswordChanged(changed) => self.password_changed(changed),
            Message::Rename(_)
            | Message::Administrator(..)
            | Message::Remove(_)
            | Message::RemoveConfirmed(_) => self.change_account(message),
            Message::ChoosePicture => self.choose_picture(),
            Message::Picture(shaped) => self.set_picture(Some(shaped.clone())),
            Message::ForgetPicture => self.set_picture(None),
            Message::PictureSet(shaped) => {
                if let Some(shown) = self.picture.replace(shaped.clone())
                    && shown != *shaped
                    && !shown.as_os_str().is_empty()
                {
                    meridian_loop::spawn(async move {
                        let _ =
                            meridian_loop::off_thread(move || std::fs::remove_file(shown)).await;
                    });
                }
            }
            Message::Done(answer) => self.done(answer),
            Message::Password(_)
            | Message::Pin(_)
            | Message::Again(_)
            | Message::Current(_)
            | Message::New(_)
            | Message::NewAgain(_)
            | Message::FullName(_)
            | Message::Login(_)
            | Message::MadeAdministrator(_)
            | Message::AccountPassword(_)
            | Message::AccountAgain(_) => self.update_form(message),
            Message::AddAccount => {}
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let account_note = if self.loaded && self.own().is_none() {
            tr!("account-service-unavailable")
        } else {
            String::new()
        };
        let mut groups: Vec<View<_>> = vec![
            section(tr!("your-account"))
                .description(account_note)
                .rows(self.own_rows(ui))
                .key("account")
                .into(),
        ];
        let pins = self.pin_rows();
        if !pins.is_empty() {
            groups.push(
                section(tr!("pin"))
                    .description(tr!("unlocks-the-screen-in-place-of"))
                    .rows(pins)
                    .fade_transition(Spring::QUICK)
                    .key("pin")
                    .into(),
            );
        }
        if self.administrator() {
            groups.push(self.others());
        }
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        Some(match self.open.as_ref()? {
            Open::Pin(form) => {
                let changing = matches!(
                    self.kept,
                    Kept::Known {
                        length: Some(_),
                        ..
                    }
                );
                pin_form(ui, form, changing)
            }
            Open::Password(form) => password_form(ui, form),
            Open::Account(form) => account_form(ui, form, &self.accounts),
            Open::Removing(account) => alert(tr!("remove-name", name = &account.name))
                .body(tr!("their-files-can-be-kept-or"))
                .answer(tr!("cancel"), Answer::Plain, told(Message::Close))
                .answer(
                    tr!("keep-files"),
                    Answer::Plain,
                    told(Message::RemoveConfirmed(false)),
                )
                .answer(
                    tr!("remove-files"),
                    Answer::Destructive,
                    told(Message::RemoveConfirmed(true)),
                )
                .into(),
        })
    }
}

fn account_error(error: &AccountError) -> String {
    match error {
        AccountError::Refused(message) => message.clone(),
        AccountError::Unhashed => tr!("could-not-hash-password"),
        AccountError::Uid(uid) => tr!("user-id-cannot-be-used", uid = &uid.to_string()),
    }
}

#[cfg(test)]
mod tests;
