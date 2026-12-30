//! The page of what was copied: the shell's clipboard history, newest first,
//! each entry typed as it is tapped; along the bottom a key back to the
//! letters, a button forgetting them all and Backspace.

use meridian_locale::tr;
use std::{
    cell::RefCell,
    pin::pin,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

use futures_util::StreamExt;
use meridian_loop::bus;
use meridian_toolkit::{
    Align, Axis, Insets, Sender, View, Widget, WidgetInput, WidgetLayout, WidgetLook, column,
    empty, label, overlay, row, scroll, surface::WidgetMaterial,
};

use crate::keys::{KEY_MARGIN, KEY_RADIUS, Message, font};

const SHELL: &str = "org.hexmoss.meridian.Shell";
const PATH: &str = "/org/hexmoss/meridian/Shell/ClipboardHistory";
const NAME: &str = "org.hexmoss.meridian.Keyboard";
const INTERFACE: &str = "org.hexmoss.meridian.ClipboardHistory";
const SHOWN_CHARS: usize = 300;
const SHOWN_LINES: usize = 2;
const ENTRY_HEIGHT: f32 = 40.0;
const ENTRY_MAX_WIDTH: f32 = 720.0;
const BAR_KEY_WIDTH: f32 = 76.0;
const ENTRY_PADDING: Insets = Insets {
    top: 6.0,
    right: 12.0,
    bottom: 6.0,
    left: 12.0,
};
const CLEAR_PADDING: Insets = Insets {
    top: 0.0,
    right: 14.0,
    bottom: 0.0,
    left: 14.0,
};

static NAME_OWNED: AtomicBool = AtomicBool::new(false);

pub struct ClipboardPage {
    /// What the history holds, as last read.
    pub entries: Vec<String>,
    sender: Sender<Message>,
    heard: Rc<RefCell<Option<meridian_loop::Task>>>,
}

impl ClipboardPage {
    /// The page, telling the entries it reads through `sender`.
    pub fn new(sender: Sender<Message>) -> Self {
        Self {
            entries: Vec::new(),
            sender,
            heard: Rc::default(),
        }
    }

    /// Reads the entries anew, and hears the history change from now on.
    pub fn show(&self) {
        let (sender, heard) = (self.sender.clone(), Rc::clone(&self.heard));
        meridian_loop::spawn(async move {
            let Some(bus) = session_bus().await else {
                return;
            };
            ensure_name(&bus).await;
            if heard.borrow().is_none() {
                match bus::signals(&bus, (Some(SHELL), PATH, INTERFACE), Some("Changed")).await {
                    Ok(changes) => {
                        let told = sender.clone();
                        heard.replace(Some(meridian_loop::Task::start(async move {
                            let mut changes = pin!(changes);
                            while changes.next().await.is_some() {
                                told.send(Message::ClipboardChanged);
                            }
                        })));
                    }
                    Err(error) => {
                        tracing::warn!("the clipboard history is not followed: {error}");
                    }
                }
            }
            sender.send(Message::Entries(entries(&bus).await));
        });
    }

    /// The page, `row_height` the height of a row of keys, `first` and `last` at
    /// the ends of its bottom row.
    pub fn view(
        &self,
        row_height: f32,
        first: View<Message>,
        last: View<Message>,
    ) -> View<Message> {
        let has_entries = !self.entries.is_empty();
        let place: View<Message> = if has_entries {
            let entries = self
                .entries
                .iter()
                .enumerate()
                .map(|(index, text)| entry_view(index, text));
            let rows = column(entries).clamp(ENTRY_MAX_WIDTH, ENTRY_MAX_WIDTH);
            scroll(Axis::Down, rows).expand().into()
        } else {
            label(tr!("nothing-copied-yet"))
                .opacity(0.6)
                .align(Align::Center, Align::Center)
                .expand()
                .into()
        };
        let bar = bottom_bar(row_height, first, last, has_entries);
        column![place, bar].into()
    }
}

fn entry_view(index: usize, text: &str) -> View<Message> {
    overlay![
        label(preview_text(text))
            .font(font(14.0))
            .max_lines(SHOWN_LINES)
            .ellipsize()
            .margin(ENTRY_PADDING)
            .align(Align::Start, Align::Center)
    ]
    .min_size(0.0, ENTRY_HEIGHT)
    .margin(Insets::all(KEY_MARGIN))
    .radius(KEY_RADIUS)
    .control(true)
    .on_press(Message::Paste(text.to_owned()))
    .key(index)
    .into()
}

fn bottom_bar(
    row_height: f32,
    first: View<Message>,
    last: View<Message>,
    has_entries: bool,
) -> View<Message> {
    let first = first.min_size(BAR_KEY_WIDTH, 0.0);
    let clear = overlay![
        label(tr!("clear-all"))
            .font(font(13.5))
            .ellipsize()
            .margin(CLEAR_PADDING)
            .align(Align::Center, Align::Center)
    ]
    .min_size(BAR_KEY_WIDTH, 0.0)
    .margin(Insets::all(KEY_MARGIN))
    .radius(KEY_RADIUS)
    .control(true)
    .enabled(has_entries)
    .on_press(Message::ClearClipboard);
    let last = last.min_size(BAR_KEY_WIDTH, 0.0);
    row![first, clear, empty().expand_width(), last]
        .min_size(0.0, row_height)
        .into()
}

fn preview_text(text: &str) -> String {
    let mut out = String::new();
    let mut count = 0_usize;
    for raw_line in text.lines() {
        let mut words = raw_line.split_whitespace();
        let Some(first) = words.next() else {
            continue;
        };
        if !out.is_empty() && !push_bounded(&mut out, &mut count, "\n") {
            return finish_truncated(out);
        }
        if !push_bounded(&mut out, &mut count, first) {
            return finish_truncated(out);
        }
        for word in words {
            if !push_bounded(&mut out, &mut count, " ") || !push_bounded(&mut out, &mut count, word)
            {
                return finish_truncated(out);
            }
        }
    }
    out
}

fn push_bounded(out: &mut String, count: &mut usize, piece: &str) -> bool {
    for ch in piece.chars() {
        if *count >= SHOWN_CHARS {
            return false;
        }
        out.push(ch);
        *count += 1;
    }
    true
}

fn finish_truncated(mut out: String) -> String {
    while out.ends_with([' ', '\n']) {
        out.pop();
    }
    out.push('…');
    out
}

/// Takes the keyboard's name on the session bus: the shell tells what was
/// copied to its owner alone.
pub fn own_name() {
    meridian_loop::spawn(async {
        let Some(bus) = session_bus().await else {
            return;
        };
        ensure_name(&bus).await;
    });
}

#[expect(
    clippy::default_trait_access,
    reason = "no flags, of a type from a crate this one does not name"
)]
async fn ensure_name(bus: &zbus::Connection) {
    if NAME_OWNED.load(Ordering::Acquire) {
        return;
    }
    // Owned as long as the keyboard runs, and waited for while another
    // holds it.
    match bus.request_name_with_flags(NAME, Default::default()).await {
        Ok(
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner,
        ) => {
            NAME_OWNED.store(true, Ordering::Release);
        }
        Ok(_) => tracing::warn!("{NAME} is another's: the clipboard history is not shown"),
        Err(error) => tracing::warn!("{NAME} was not taken: {error}"),
    }
}

async fn session_bus() -> Option<zbus::Connection> {
    bus::session()
        .await
        .inspect_err(|error| tracing::warn!("no session bus for the clipboard history: {error}"))
        .ok()
}

async fn call<R>(bus: &zbus::Connection, method: &str) -> zbus::Result<Option<R>>
where
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    zbus::proxy::Builder::<zbus::Proxy<'_>>::new(bus)
        .destination(SHELL)
        .path(PATH)
        .interface(INTERFACE)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?
        .call_with_flags(method, zbus::proxy::MethodFlags::NO_AUTO_START, &())
        .await
}

async fn entries(bus: &zbus::Connection) -> Vec<String> {
    match call::<Vec<String>>(bus, "Entries").await {
        Ok(entries) => entries.unwrap_or_default(),
        Err(error) => {
            tracing::warn!("the clipboard history was not read: {error}");
            Vec::new()
        }
    }
}

pub fn clear_history() {
    meridian_loop::spawn(async {
        let Some(bus) = session_bus().await else {
            return;
        };
        ensure_name(&bus).await;
        if let Err(error) = call::<()>(&bus, "Clear").await {
            tracing::warn!("the clipboard history was not cleared: {error}");
        }
    });
}

#[cfg(test)]
mod tests;
