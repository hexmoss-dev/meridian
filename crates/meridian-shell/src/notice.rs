//! One notification as the toolkit draws it, on a banner and in the
//! Control Center's list alike: its icon, the app and how long ago it
//! came, its summary and body, the buttons for what it offers and one to
//! dismiss it. A press on it does what it offers by default; dragged aside
//! far enough it is thrown away. A banner answers one in place where it
//! can be.

use meridian_locale::tr;
use std::{collections::HashMap, rc::Rc};

use meridian_desktop::DesktopEntry;
use meridian_toolkit::{
    Align, Axis, Drag, Font, Insets, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion, column, entry, icon, label, overlay, paint, picture, row,
    style::{Style, Tier},
    surface::WidgetMaterial,
};
use zbus::zvariant::Value;

use crate::{
    Shell, apps,
    control_center::alerts,
    notifications::{Activated, Notice, ago},
};

/// How round one is in a card or a menu, and as a banner of its own, and
/// how far in its content is.
pub const RADIUS: f32 = 10.0;
pub const BANNER_RADIUS: f32 = 18.5;
const PADDING: Insets = Insets {
    top: 12.0,
    right: 10.0,
    bottom: 12.0,
    left: 14.0,
};
const ICON: f32 = 32.0;
const SPACING: f32 = 12.0;
const LINE_SPACING: f32 = 2.0;
const BUTTON_SPACING: f32 = 6.0;
const DISMISS: f32 = 24.0;
const SYMBOL: f32 = 16.0;
pub const PILL: f32 = 28.0;
const ACTION: f32 = 32.0;
const PILL_SIDES: f32 = 12.0;
const SUMMARY_FONT: Font = Font::HEADING;
const BODY_FONT: Font = Font::BODY;
const SMALL_FONT: Font = Font::BODY.size(9.17);
const PILL_FONT: Font = Font::BODY.size(10.0);
const SMALL_OPACITY: f32 = 0.7;
const THROWN: f32 = 1.0 / 3.0;
/// How long a swipe's release velocity is projected forward to decide whether
/// it throws a card away (matching the compositor's 150 ms gesture coast).
const THROW_COAST: f32 = 0.15;

/// What is done with a notification drawn.
#[derive(Debug, Clone)]
pub enum Event {
    Dismiss(u32),
    /// What it offers was pressed, by its key; "default" for a press on it.
    Activate(u32, String),
    OpenLink(u32, String),
    Copy(u32, String),
    Dragged(u32, Drag),
    /// Its field for an answer in place asked for.
    Reply(u32),
    /// What its field for an answer holds, as it is edited.
    Answered(u32, String),
    /// That answer sent.
    Send(u32),
}

/// How one is drawn besides what it says: whether its code was copied,
/// how far it is dragged aside, which way it slides out as it goes,
/// whether it is a banner, and its answer in place while it is answered;
/// and whether only a finger moving sideways drags it, as in a list that
/// scrolls down under the finger.
#[derive(Clone, Copy, Default)]
pub struct Shown<'a> {
    pub copied: bool,
    pub dragged: Option<f32>,
    pub going: Option<f32>,
    pub going_velocity: Option<f32>,
    pub banner: bool,
    pub answer: Option<&'a str>,
    pub sideways: bool,
}

fn resolve_activated(all: &[DesktopEntry], target: &Activated) -> Option<DesktopEntry> {
    match target {
        Activated::Entry(entry) | Activated::EntryAction { entry, .. } => apps::find_in(all, entry),
        Activated::App(app) => alerts::entry_named_in(all, app).cloned(),
    }
}

fn action_of(target: &Activated) -> Option<&str> {
    match target {
        Activated::EntryAction { action, .. } => Some(action.as_str()),
        Activated::Entry(_) | Activated::App(_) => None,
    }
}

async fn activate_dbus_action(
    bus: &zbus::Connection,
    app: &DesktopEntry,
    action: &str,
    token: Option<&str>,
) -> bool {
    let mut data: HashMap<&str, Value<'_>> = HashMap::new();
    if let Some(token) = token {
        data.insert("activation-token", Value::from(token));
        data.insert("desktop-startup-id", Value::from(token));
    }
    let name = app.app_id();
    let path = meridian_desktop::launch::object_path(name);
    let body = (action, Vec::<Value<'_>>::new(), data);
    bus.call_method(
        Some(name),
        path.as_str(),
        Some("org.freedesktop.Application"),
        "ActivateAction",
        &body,
    )
    .await
    .inspect_err(|error| {
        tracing::debug!(
            "notification ActivateAction({action}) on {} failed: {error}",
            app.id()
        );
    })
    .is_ok()
}

fn run_activated(shell: Rc<Shell>, app: DesktopEntry, action: Option<String>) {
    let Some(action) = action else {
        apps::bring_up(&shell, &app);
        return;
    };
    if !app.dbus_activatable() {
        if app.actions().iter().any(|offered| offered.id == action) {
            apps::run_action(&app, &action);
        } else {
            apps::bring_up(&shell, &app);
        }
        return;
    }
    let token = shell.display.activation_token(Some(app.app_id()));
    meridian_loop::spawn(async move {
        let activated = match meridian_loop::bus::session().await {
            Ok(bus) => activate_dbus_action(&bus, &app, &action, token.as_deref()).await,
            Err(error) => {
                tracing::debug!(
                    "no session bus for notification ActivateAction({action}) on {}: {error}",
                    app.id()
                );
                false
            }
        };
        if !activated {
            apps::bring_up(&shell, &app);
        }
    });
}

/// Does what a press on the notification `id` asks: what it offers as
/// `action`, "default" for a press on it. When no live poster handles the
/// action, runs the app's matching action or brings up the app it names,
/// starting it if needed.
pub fn activate(shell: &Rc<Shell>, id: u32, action: &str) {
    let token = shell.display.activation_token(None);
    let Some(target) = shell.notifications.activate(id, action, token) else {
        return;
    };
    let action = action_of(&target).map(str::to_owned);
    let shell = Rc::clone(shell);
    apps::resolve_fresh(
        move |all| resolve_activated(all, &target),
        move |app| {
            if let Some(app) = app {
                run_activated(shell, app, action);
            }
        },
    );
}

/// Whether one `width` wide let go `dx` aside at `vx` px/s is thrown away.
pub fn thrown(dx: f32, vx: f32, width: f32) -> bool {
    let projected = dx + vx * THROW_COAST;
    dx.abs() > width * THROWN || (dx * vx >= 0.0 && projected.abs() > width * THROWN)
}

/// `notice` drawn `width` wide as `shown` says, what is done with it
/// told through `heard`.
pub fn view<M: 'static>(
    _style: &Style,
    notice: &Notice,
    shown: Shown<'_>,
    width: f32,
    heard: &Rc<dyn Fn(Event) -> M>,
) -> View<M> {
    let shown_icon = shown_icon(notice);
    let small = |text: String| label(text).font(SMALL_FONT).opacity(SMALL_OPACITY);
    let mut lines: Vec<View<_>> = vec![
        row![
            small(notice.app.clone())
                .ellipsize()
                .expand_width()
                .align(Align::Start, Align::Center),
            small(ago(notice.time)).align(Align::End, Align::Center),
        ]
        .spacing(BUTTON_SPACING)
        .into(),
        label(notice.summary.as_str())
            .font(SUMMARY_FONT)
            .wrap()
            .max_lines(2)
            .align(Align::Start, Align::Start)
            .into(),
    ];
    if !notice.body.is_empty() {
        let (ranges, targets): (Vec<_>, Vec<_>) = notice.body_links.iter().cloned().unzip();
        let opening = Rc::clone(heard);
        let id = notice.id;
        lines.push(
            label(notice.body.as_str())
                .links(ranges, move |link| {
                    opening(Event::OpenLink(id, targets[link].clone()))
                })
                .font(BODY_FONT)
                .wrap()
                .max_lines(3)
                .align(Align::Start, Align::Start)
                .into(),
        );
    }
    let buttons = buttons(notice, shown, heard);
    if !buttons.is_empty() {
        lines.push(
            row(buttons)
                .spacing(BUTTON_SPACING)
                .margin(Insets {
                    top: BUTTON_SPACING,
                    ..Insets::default()
                })
                .align(Align::Start, Align::Start)
                .into(),
        );
    }
    if let (true, Some(answer), Some((_, placeholder))) =
        (shown.banner, shown.answer, &notice.reply)
    {
        lines.push(answer_field(notice.id, answer, placeholder, heard));
    }
    let dismiss =
        close(tr!("dismiss"), heard(Event::Dismiss(notice.id))).align(Align::End, Align::Start);
    let id = notice.id;
    let dragging = Rc::clone(heard);
    let mut card = overlay![
        row![
            overlay![shown_icon]
                .min_size(ICON, ICON)
                .max_width(ICON)
                .align(Align::Start, Align::Start),
            column(lines)
                .spacing(LINE_SPACING)
                .expand_width()
                .align(Align::Fill, Align::Start),
            dismiss,
        ]
        .spacing(SPACING)
        .margin(PADDING)
    ]
    .radius(if shown.banner { BANNER_RADIUS } else { RADIUS });
    card = if shown.banner {
        card.part(Tier::Card)
    } else {
        card.background(paint::GLASS_CONTROL).inset()
    };
    let dragged = move |drag| dragging(Event::Dragged(id, drag));
    card = if shown.sideways {
        card.on_drag_along(Axis::Across, dragged)
    } else {
        card.on_drag(dragged)
    };
    card = card.on_press(heard(Event::Activate(id, "default".to_owned())));
    moved(card.into(), shown, width)
}

fn close<M: 'static>(tooltip: String, pressed: M) -> View<M> {
    overlay![icon("window-close-symbolic", SYMBOL).align(Align::Center, Align::Center)]
        .min_size(DISMISS, DISMISS)
        .radius(meridian_toolkit::style::control_radius(DISMISS))
        .item_control(false)
        .tooltip(tooltip)
        .on_press(pressed)
        .into()
}

fn moved<M>(card: View<M>, shown: Shown<'_>, width: f32) -> View<M> {
    if let Some(toward) = shown.going {
        let mut card = card.offset(toward * width, 0.0).opacity(0.0);
        if let Some(vx) = shown.going_velocity.filter(|&vx| vx * toward > 0.0) {
            card = card.offset_velocity(vx, 0.0);
        }
        return card;
    }
    match shown.dragged {
        Some(by) => card
            .offset(by, 0.0)
            .opacity((1.0 - by.abs() / (width * THROWN) / 2.0).clamp(0.0, 1.0)),
        None => card,
    }
}

fn buttons<M: 'static>(
    notice: &Notice,
    shown: Shown<'_>,
    heard: &Rc<dyn Fn(Event) -> M>,
) -> Vec<View<M>> {
    let mut buttons = Vec::new();
    if let Some(code) = &notice.code {
        let text = if shown.copied {
            tr!("copied")
        } else {
            tr!("copy-code", code = code)
        };
        buttons.push(pill(
            &text,
            ACTION,
            heard(Event::Copy(notice.id, code.clone())),
        ));
    }
    for (link, place) in &notice.links {
        let text = if notice.links.len() == 1 {
            tr!("open-link")
        } else {
            tr!("open-place", place = place)
        };
        buttons.push(
            pill(
                &text,
                ACTION,
                heard(Event::OpenLink(notice.id, link.clone())),
            )
            .tooltip(link.clone()),
        );
    }
    buttons.extend(
        notice
            .actions
            .iter()
            .map(|(key, text)| pill(text, ACTION, heard(Event::Activate(notice.id, key.clone())))),
    );
    if let (true, Some((text, _))) = (shown.banner, &notice.reply) {
        buttons.push(pill(text, ACTION, heard(Event::Reply(notice.id))));
    }
    buttons
}

fn answer_field<M: 'static>(
    id: u32,
    answer: &str,
    placeholder: &str,
    heard: &Rc<dyn Fn(Event) -> M>,
) -> View<M> {
    let editing = Rc::clone(heard);
    row![
        entry(answer)
            .placeholder(placeholder)
            .focus_on_show()
            .on_input(move |text| editing(Event::Answered(id, text)))
            .on_submit(heard(Event::Send(id)))
            .expand_width()
            .align(Align::Fill, Align::Center),
        pill(&tr!("send"), ACTION, heard(Event::Send(id))),
    ]
    .spacing(BUTTON_SPACING)
    .margin(Insets {
        top: BUTTON_SPACING,
        ..Insets::default()
    })
    .into()
}

/// A pill `height` tall of `text` doing `pressed`, cut short where it is
/// too long.
pub fn pill<M: 'static>(text: &str, height: f32, pressed: M) -> View<M> {
    overlay![
        label(text)
            .font(PILL_FONT)
            .ellipsize()
            .margin(Insets {
                top: 0.0,
                right: PILL_SIDES,
                bottom: 0.0,
                left: PILL_SIDES,
            })
            .align(Align::Center, Align::Center)
    ]
    .min_size(0.0, height)
    .radius(meridian_toolkit::style::control_radius(height))
    .control(true)
    .on_press(pressed)
    .into()
}

fn shown_icon<M>(notice: &Notice) -> View<M> {
    match &notice.image {
        Some(path) => picture(path.clone()),
        None => app_icon(notice, ICON),
    }
}

fn app_icon<M>(notice: &Notice, size: f32) -> View<M> {
    match meridian_desktop::Icon::from_notification(&notice.icon) {
        meridian_desktop::Icon::File(path) => picture(path).min_size(size, size),
        meridian_desktop::Icon::Named(name) => icon(name, size).into(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use meridian_desktop::{DesktopEntry, KeyFile};

    use super::{action_of, resolve_activated, thrown};
    use crate::notifications::Activated;

    #[test]
    fn thrown_accepts_fast_flicks_and_rejects_reversed_drag() {
        let width = 360.0;
        // Slow drag past 1/3 width throws.
        assert!(thrown(130.0, 0.0, width));
        // Short slow drag does not throw.
        assert!(!thrown(60.0, 0.0, width));
        // Short fast flick in drag direction throws via projected coast.
        assert!(thrown(40.0, 800.0, width));
        // Reversing direction mid-drag does not throw via velocity.
        assert!(!thrown(80.0, -1000.0, width));
    }

    #[test]
    fn resolve_activated_matches_entry_and_entry_action() {
        let entry = DesktopEntry::of(
            "org.example.Updates.desktop",
            Path::new("/tmp/org.example.Updates.desktop"),
            KeyFile::parse(
                "[Desktop Entry]\nType=Application\nName=Updates\nDBusActivatable=true\nExec=updates\n",
            ),
        )
        .expect("desktop entry");
        let all = [entry.clone()];

        let action_target = Activated::EntryAction {
            entry: "org.example.Updates".to_owned(),
            action: "show-updates".to_owned(),
        };
        assert_eq!(resolve_activated(&all, &action_target), Some(entry.clone()));
        assert_eq!(action_of(&action_target), Some("show-updates"));

        let entry_target = Activated::Entry("org.example.Updates".to_owned());
        assert_eq!(resolve_activated(&all, &entry_target), Some(entry));
        assert_eq!(action_of(&entry_target), None);
    }
}
