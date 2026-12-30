//! Dialogs and confirmation prompts for keyboard shortcuts.

use meridian_config::groups::{AppShortcut, CustomShortcut};
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Answer, Font, Insets, View, Weight, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, accelerator, column, dialog, entry, entry_row, form_dialog, icon, label, row,
    section, sections,
};

use super::{Editing, Message, Recording};
use crate::window::{Asked, Message as Shown, Reply, Ui};

const DIALOG_WIDTH: f32 = 420.0;
const STATUS_ICON: f32 = 96.0;
const STATUS_TITLE_FONT: Font = Font::BODY.weight(Weight::EXTRA_BOLD).size(13.75);

pub(super) fn recording_dialog(
    recording: &Recording,
    customized: bool,
    title: String,
    taken_title: Option<String>,
) -> View<Shown> {
    let description = match (&recording.taken, taken_title) {
        (Some(taken), Some(action)) => tr!(
            "shortcut-is-used-for-action-replace",
            shortcut = &accelerator::label(&taken.accelerator),
            action = &action
        ),
        _ => tr!("press-the-new-shortcut-esc-to"),
    };
    let reset = meridian_toolkit::button(tr!("reset")).large();
    let reset = if customized {
        reset.on_press(Shown::Shortcuts(Message::Reset))
    } else {
        reset.enabled(false).role(meridian_toolkit::Role::Button)
    };
    let mut buttons = vec![reset.key("reset")];
    if recording.taken.is_some() {
        buttons.push(
            meridian_toolkit::button(tr!("replace"))
                .large()
                .suggested()
                .on_press(Shown::Shortcuts(Message::Replace))
                .key("replace"),
        );
    }
    let content = column![
        icon(
            "preferences-desktop-keyboard-shortcuts-symbolic",
            STATUS_ICON,
        )
        .opacity(0.5)
        .align(Align::Center, Align::Center),
        label(title.clone())
            .font(STATUS_TITLE_FONT)
            .wrap()
            .centered()
            .margin(Insets {
                top: 12.0,
                ..Insets::default()
            })
            .key("title"),
        label(description).wrap().centered().key("description"),
        row(buttons)
            .spacing(12.0)
            .align(Align::Center, Align::Center)
            .margin(Insets {
                top: 14.0,
                ..Insets::default()
            })
            .key("buttons"),
    ]
    .spacing(12.0)
    .margin(Insets {
        top: 20.0,
        right: 18.0,
        bottom: 24.0,
        left: 18.0,
    });
    // The title is set large in the content, so the header has none.
    dialog("", Shown::Shortcuts(Message::CloseRecording), content)
        .width(DIALOG_WIDTH)
        .accessible_name(title)
        .on_key(|keystroke| Some(Shown::Struck(keystroke.clone())))
        .into()
}

pub(super) fn editing_dialog(ui: &Ui, editing: &Editing) -> View<Shown> {
    let field = |id: &'static str, title: String, text: &str, typed: fn(String) -> Message| {
        let draft = format!("shortcut:{id}");
        let field = entry(text)
            .on_input(move |text| Shown::Shortcuts(typed(text)))
            .on_submit(Shown::Shortcuts(Message::Save))
            .on_focus(move |focused| {
                if focused {
                    Shown::Draft(draft.clone(), String::new())
                } else {
                    Shown::Undraft(draft.clone())
                }
            })
            .align(Align::Fill, Align::Center);
        let field = if id == "name" {
            field.focus_on_show()
        } else {
            field
        };
        entry_row(title, field).key(id)
    };
    let (title, confirm) = if editing.index.is_some() {
        (tr!("edit-shortcut"), tr!("save"))
    } else {
        (tr!("add-shortcut"), tr!("add"))
    };
    let content = sections([section("").rows([
        field("name", tr!("name"), &editing.name, Message::Name),
        field(
            "command",
            tr!("command"),
            &editing.command,
            Message::Command,
        ),
    ])])
    .scrolled()
    .max_content_size(ui.dialog_room());
    form_dialog(title, content)
        .width(DIALOG_WIDTH)
        .cancel(tr!("cancel"), Shown::Shortcuts(Message::CloseEditing))
        .confirm(
            confirm,
            (!editing.command.trim().is_empty()).then_some(Shown::Shortcuts(Message::Save)),
        )
        .into()
}

pub(super) fn remove_custom_prompt(index: usize, shortcut: &CustomShortcut) -> Asked {
    Asked::new(
        tr!("remove-shortcut", shortcut = shortcut.title()),
        tr!("remove-custom-shortcut-body"),
        vec![
            Reply::close(tr!("cancel")),
            Reply::new(
                tr!("remove"),
                Answer::Destructive,
                Shown::Shortcuts(Message::RemoveCustomNow(index, shortcut.clone())),
            ),
        ],
    )
}

pub(super) fn remove_app_prompt(index: usize, shortcut: &AppShortcut, app_name: &str) -> Asked {
    Asked::new(
        tr!("remove-shortcut", shortcut = &shortcut.description),
        tr!("remove-app-shortcut-body", app = app_name),
        vec![
            Reply::close(tr!("cancel")),
            Reply::new(
                tr!("remove"),
                Answer::Destructive,
                Shown::Shortcuts(Message::RemoveAppNow(
                    index,
                    shortcut.app_id.clone(),
                    shortcut.id.clone(),
                )),
            ),
        ],
    )
}
