//! Dialog forms for PIN management, password changes, and adding accounts.

use meridian_dm::pin;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Secret, View, Widget, WidgetInput, WidgetLayout, entry, entry_row, form_dialog,
    password_entry, section, sections, switch_row,
};

use super::{Message, told};
use crate::{
    accounts::{self, Account},
    window::{Message as Shown, Ui},
};

const DIALOG_WIDTH: f32 = 420.0;

/// What the PIN form asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// A PIN, the first or in place of the one kept.
    Set,
    Remove,
}

#[derive(Default)]
pub(super) struct Asking {
    pub(super) waiting: bool,
    pub(super) refused: Option<String>,
}

pub(super) struct PinForm {
    pub(super) asked: Asked,
    pub(super) password: Secret,
    pub(super) pin: Secret,
    pub(super) again: Secret,
    pub(super) asking: Asking,
}

impl PinForm {
    pub(super) fn ready(&self) -> bool {
        !self.asking.waiting
            && !self.password.is_empty()
            && (self.asked == Asked::Remove
                || pin::valid(self.pin.as_str()) && self.pin.as_str() == self.again.as_str())
    }

    pub(super) fn trouble(&self) -> String {
        if let Some(refused) = &self.asking.refused {
            return refused.clone();
        }
        let (typed, again) = (self.pin.as_str(), self.again.as_str());
        // Too short is only not done yet.
        let wrong = typed.len() > pin::LONGEST || !typed.bytes().all(|byte| byte.is_ascii_digit());
        if self.asked == Asked::Set && wrong {
            tr!("a-pin-is-4-to-12")
        } else if self.asked == Asked::Set && !again.is_empty() && typed != again {
            tr!("the-pins-differ")
        } else {
            String::new()
        }
    }
}

#[derive(Default)]
pub(super) struct PasswordForm {
    pub(super) current: Secret,
    pub(super) new: Secret,
    pub(super) again: Secret,
    pub(super) asking: Asking,
}

impl PasswordForm {
    pub(super) fn ready(&self) -> bool {
        !self.asking.waiting
            && !self.current.is_empty()
            && !self.new.is_empty()
            && self.new.as_str() == self.again.as_str()
    }
}

#[derive(Default)]
pub(super) struct AccountForm {
    pub(super) name: String,
    pub(super) login: Option<String>,
    pub(super) administrator: bool,
    pub(super) password: Secret,
    pub(super) again: Secret,
    pub(super) asking: Asking,
}

impl AccountForm {
    pub(super) fn login(&self) -> String {
        self.login
            .clone()
            .unwrap_or_else(|| accounts::login_for(&self.name))
    }

    pub(super) fn ready(&self, taken: &[Account]) -> bool {
        let login = self.login();
        !self.asking.waiting
            && !self.name.trim().is_empty()
            && accounts::valid_login(&login)
            && !taken.iter().any(|account| account.login == login)
            && !self.password.is_empty()
            && self.password.as_str() == self.again.as_str()
    }

    pub(super) fn trouble(&self, taken: &[Account]) -> String {
        if let Some(refused) = &self.asking.refused {
            return refused.clone();
        }
        let login = self.login();
        if !login.is_empty() && !accounts::valid_login(&login) {
            tr!("a-login-is-lower-case-letters")
        } else if taken.iter().any(|account| account.login == login) {
            tr!("an-account-has-that-login")
        } else if !self.again.is_empty() && self.password.as_str() != self.again.as_str() {
            tr!("the-passwords-differ")
        } else {
            String::new()
        }
    }
}

pub(super) enum Open {
    Pin(PinForm),
    Password(PasswordForm),
    Account(AccountForm),
    Removing(Account),
}

pub(super) fn pin_form(ui: &Ui, form: &PinForm, changing: bool) -> View<Shown> {
    let mut rows = vec![secret_field(
        ("password", tr!("password")),
        &form.password,
        Message::Password,
        (false, true, form.asking.waiting),
    )];
    if form.asked == Asked::Set {
        rows.push(secret_field(
            ("pin", tr!("new-pin")),
            &form.pin,
            Message::Pin,
            (true, false, form.asking.waiting),
        ));
        rows.push(secret_field(
            ("again", tr!("new-pin-again")),
            &form.again,
            Message::Again,
            (true, false, form.asking.waiting),
        ));
    }
    let trouble = form.trouble();
    let about = if !trouble.is_empty() {
        trouble
    } else if form.asked == Asked::Remove {
        tr!("only-the-password-will-unlock-the")
    } else {
        tr!("n-4-to-12-digits-which-unlock")
    };
    let (title, confirm) = match form.asked {
        Asked::Set if changing => (tr!("change-pin-2"), tr!("change")),
        Asked::Set => (tr!("set-up-pin-2"), tr!("set-up")),
        Asked::Remove => (tr!("remove-pin"), tr!("remove")),
    };
    form_view(ui, (title, confirm), about, rows, form.ready())
}

pub(super) fn password_form(ui: &Ui, form: &PasswordForm) -> View<Shown> {
    let waiting = form.asking.waiting;
    let rows = vec![
        secret_field(
            ("current", tr!("current-password")),
            &form.current,
            Message::Current,
            (false, true, waiting),
        ),
        secret_field(
            ("new", tr!("new-password")),
            &form.new,
            Message::New,
            (false, false, waiting),
        ),
        secret_field(
            ("new-again", tr!("new-password-again")),
            &form.again,
            Message::NewAgain,
            (false, false, waiting),
        ),
    ];
    let about = form.asking.refused.clone().unwrap_or_else(|| {
        if !form.again.is_empty() && form.new.as_str() != form.again.as_str() {
            tr!("the-passwords-differ")
        } else {
            tr!("the-password-logs-in-and-unlocks")
        }
    });
    form_view(
        ui,
        (tr!("change-password"), tr!("change")),
        about,
        rows,
        form.ready(),
    )
}

pub(super) fn account_form(ui: &Ui, form: &AccountForm, accounts: &[Account]) -> View<Shown> {
    let waiting = form.asking.waiting;
    let field = |id: &'static str, title: String, text: String, edited: fn(String) -> Message| {
        let draft = format!("users:{id}");
        let entry = entry(&text)
            .on_input(move |text| told(edited(text)))
            .on_submit(told(Message::Confirm))
            .on_focus(move |focus| {
                if focus {
                    Shown::Draft(draft.clone(), String::new())
                } else {
                    Shown::Undraft(draft.clone())
                }
            })
            .enabled(!waiting)
            .align(Align::Fill, Align::Center);
        View::from(entry_row(title, entry).key(id))
    };
    let rows = vec![
        field(
            "full-name",
            tr!("full-name"),
            form.name.clone(),
            Message::FullName,
        ),
        field("login", tr!("login"), form.login(), Message::Login),
        switch_row(
            tr!("administrator"),
            form.administrator,
            told(Message::MadeAdministrator(!form.administrator)),
        )
        .subtitle(tr!("can-add-and-remove-accounts-and"))
        .key("administrator")
        .into(),
        secret_field(
            ("account-password", tr!("password")),
            &form.password,
            Message::AccountPassword,
            (false, false, waiting),
        ),
        secret_field(
            ("account-again", tr!("password-again")),
            &form.again,
            Message::AccountAgain,
            (false, false, waiting),
        ),
    ];
    let trouble = form.trouble(accounts);
    let about = if trouble.is_empty() {
        tr!("the-account-can-log-in-once")
    } else {
        trouble
    };
    form_view(
        ui,
        (tr!("add-account"), tr!("add")),
        about,
        rows,
        form.ready(accounts),
    )
}

fn secret_field(
    (id, title): (&'static str, String),
    typed: &Secret,
    edited: fn(Secret) -> Message,
    (digits, first, waiting): (bool, bool, bool),
) -> View<Shown> {
    let draft = format!("users:{id}");
    let entry = password_entry(typed)
        .on_password_input(move |text| told(edited(text)))
        .on_submit(told(Message::Confirm))
        .on_focus(move |focus| {
            if focus {
                Shown::Draft(draft.clone(), String::new())
            } else {
                Shown::Undraft(draft.clone())
            }
        })
        .enabled(!waiting)
        .align(Align::Fill, Align::Center);
    let entry = if digits { entry.numeric() } else { entry };
    let entry = if first { entry.focus_on_show() } else { entry };
    entry_row(title, entry).key(("field", id)).into()
}

fn form_view(
    ui: &Ui,
    (title, confirm): (String, String),
    about: String,
    rows: Vec<View<Shown>>,
    ready: bool,
) -> View<Shown> {
    let content = sections([section("").description(about).rows(rows)])
        .scrolled()
        .max_content_size(ui.dialog_room());
    form_dialog(title, content)
        .width(DIALOG_WIDTH)
        .cancel(tr!("cancel"), told(Message::Close))
        .confirm(confirm, ready.then(|| told(Message::Confirm)))
        .into()
}
