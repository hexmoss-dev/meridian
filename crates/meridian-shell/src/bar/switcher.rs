//! The workspaces of the bar's display: the shown one a lit capsule of the
//! icons of the apps with windows on it, every other a dot in its place,
//! brighter while it holds windows. The pointer on the dot of one holding
//! windows opens it there to look into, the shown one shrinking to a dot in
//! the accent; on an empty one's dot it stretches the dot long, as the
//! shown one is while it is empty. Each goes from one to the other on a
//! spring, icons coming out of a capsule and going back in.
//!
//! An icon of the shown workspace focuses its app, or opens its menu by
//! the secondary button; one of a workspace looked into goes there and
//! focuses its app, the secondary button only going there. The middle
//! button opens the overview, and the wheel goes through the workspaces.
//! A finger does nothing but open the overview and close it.

use meridian_locale::tr;
use std::rc::Rc;

use meridian_toolkit::{
    Align, DragData, Insets, MenuItem, Paint, Side, Spring, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, menu, overlay, paint, row, style::Style,
    surface::WidgetMaterial,
};

use super::{
    Bars, Message, Spot,
    applets::{BUTTON_MARGIN, ICON, MENU_GAP},
    dots,
};
use crate::{
    apps::{self, AppChoice},
    wayland::{Window, Workspace},
};

const DOT: f32 = 6.0;
const LONG: f32 = 22.0;
const DOT_SIDES: f32 = 4.0;
const HOLDING: f32 = 0.6;
const EMPTY: f32 = 0.25;
const CAPSULE_HEIGHT: f32 = 20.0;
const CAPSULE_SIDES: f32 = 2.0;
const ICON_ROOM: f32 = 20.0;
const ICON_SPACING: f32 = 1.0;
const PILL_SIDES: f32 = 2.0;
const SPRING: Spring = Spring::SWIFT;
const OVERVIEW: Message = Message::Switcher(Event::Overview);
/// How wide an item of an icon's menu gets before it is cut short.
const MENU_ITEM_WIDTH: f32 = 280.0;

#[derive(Debug, Clone)]
pub(super) enum Event {
    Pointed(String, String, bool),
    Unpointed(String, String),
    Left(String),
    Moved,
    Go(String, String),
    Focus(Option<(String, String)>, u32),
    Menu(Spot, String),
    Close(Vec<u32>),
    App(String, AppChoice),
    Overview,
}

#[derive(Debug, Default)]
pub(super) struct Switcher {
    looked_into: Option<(String, String)>,
    pointed: Option<(String, String)>,
    menu: Option<String>,
}

struct Resident {
    key: String,
    app: Option<meridian_desktop::DesktopEntry>,
    windows: Vec<Window>,
}

impl Bars {
    pub(super) fn switcher_view(
        &self,
        style: &Style,
        on_glass: bool,
        accent: Paint,
        spot: &Spot,
    ) -> Option<View<Message>> {
        if !self.shell.wayland.has_workspaces() {
            return None;
        }
        let output = &spot.output;
        let workspaces = self.shell.wayland.workspaces_on(Some(output));
        let windows = self.shell.wayland.windows();
        let residents: Vec<Vec<Resident>> = workspaces
            .iter()
            .map(|workspace| self.residents(&windows, output, workspace))
            .collect();
        let looked_into = self
            .switcher
            .looked_into
            .as_ref()
            .filter(|(on, _)| on == output)
            .and_then(|(_, id)| {
                workspaces
                    .iter()
                    .zip(&residents)
                    .find(|(workspace, residents)| {
                        workspace.key() == id && !workspace.active && !residents.is_empty()
                    })
                    .map(|(workspace, _)| workspace)
            });
        // Looked into, a workspace is as wide as the shown one at least,
        // for the pointer to stay on it as the shown one shrinks.
        let shown_width = workspaces
            .iter()
            .zip(&residents)
            .find(|(workspace, _)| workspace.active)
            .map_or(0.0, |(_, residents)| capsule_width(residents.len()));
        let tall = Self::button_height();
        let first_stream = dots::first_stream_index(&workspaces);
        let segments =
            workspaces
                .iter()
                .enumerate()
                .zip(&residents)
                .map(|((index, workspace), residents)| {
                    // An empty workspace is a dot, opened into nothing, and
                    // another machine's display is never opened.
                    let opened = !residents.is_empty()
                        && !workspace.stream
                        && match looked_into {
                            Some(looked_into) => looked_into.key() == workspace.key(),
                            None => workspace.active,
                        };
                    let body = if workspace.stream {
                        dots::stream_dot(workspace, Paint::Foreground(HOLDING), accent)
                    } else if opened {
                        let least = if workspace.active { 0.0 } else { shown_width };
                        self.capsule(style, on_glass, spot, workspace, residents, least)
                    } else {
                        let pointed = self
                            .switcher
                            .pointed
                            .as_ref()
                            .is_some_and(|(on, id)| on == output && id == workspace.key());
                        let long = residents.is_empty() && (workspace.active || pointed);
                        dot(workspace, !residents.is_empty(), long, accent)
                    };
                    // Pointing at an empty one leaves open what is open.
                    let opens = !workspace.stream && (workspace.active || !residents.is_empty());
                    let extra_left = if first_stream == Some(index) {
                        dots::STREAM_GAP
                    } else {
                        0.0
                    };
                    segment(output, workspace, body, opened, opens, extra_left, tall)
                });
        let (left, wheeled, wheel_end) = (output.clone(), output.clone(), output.clone());
        let pill = overlay![row(segments).margin(Insets {
            top: 0.0,
            right: PILL_SIDES,
            bottom: 0.0,
            left: PILL_SIDES,
        })]
        .min_size(0.0, tall)
        .animate(SPRING)
        .on_hover(move |on| {
            Message::Switcher(if on {
                Event::Moved
            } else {
                Event::Left(left.clone())
            })
        })
        .on_middle_press(Message::Switcher(Event::Overview))
        // A finger anywhere on it, and on each part of it the pointer
        // presses, only opens the overview and closes it.
        .on_press(Message::Switcher(Event::Moved))
        .on_touch_press(OVERVIEW)
        .on_scroll(move |delta| Message::Wheel(wheeled.clone(), delta))
        .on_scroll_end(Message::WheelEnd(wheel_end))
        .accessible_name(tr!("workspaces"));
        Some(
            pill.margin(BUTTON_MARGIN)
                .align(Align::Start, Align::Center)
                .into(),
        )
    }

    fn capsule(
        &self,
        style: &Style,
        on_glass: bool,
        spot: &Spot,
        workspace: &Workspace,
        residents: &[Resident],
        least: f32,
    ) -> View<Message> {
        let output = &spot.output;
        let content = row(residents
            .iter()
            .map(|resident| self.resident_icon(style, spot, workspace, resident)))
        .spacing(ICON_SPACING)
        .align(Align::Center, Align::Center);
        let width = capsule_width(residents.len()).max(least);
        let capsule = overlay![content]
            .min_size(width, CAPSULE_HEIGHT)
            .radius(meridian_toolkit::style::control_radius(CAPSULE_HEIGHT))
            .clip()
            .animate(SPRING);
        if workspace.active {
            return capsule.chosen(on_glass).into();
        }
        let (on, id) = (output.clone(), workspace.key().to_owned());
        let going = Message::Switcher(Event::Go(on, id));
        let secondary = going.clone();
        capsule
            .background(if on_glass {
                paint::GLASS_CONTROL_PRESSED
            } else {
                paint::CONTROL_PRESSED
            })
            .border(1.0, paint::INSET_RIM)
            .on_press(going)
            .on_touch_press(OVERVIEW)
            .on_secondary_press(move |_, _| secondary.clone())
            .into()
    }

    fn resident_icon(
        &self,
        style: &Style,
        spot: &Spot,
        workspace: &Workspace,
        resident: &Resident,
    ) -> View<Message> {
        let output = &spot.output;
        let face = apps::face_of(resident.app.as_ref(), &resident.windows).view(ICON);
        let name = resident.app.as_ref().map_or_else(
            || resident.windows[0].title.clone(),
            meridian_desktop::DesktopEntry::name,
        );
        let go = (!workspace.active).then(|| (output.clone(), workspace.key().to_owned()));
        let focus = Message::Switcher(Event::Focus(go, resident.windows[0].id));
        let icon = overlay![face.align(Align::Center, Align::Center)]
            .min_size(ICON_ROOM, ICON_ROOM)
            .radius(ICON_ROOM / 4.0)
            .flat_control()
            .on_press(focus)
            .on_touch_press(OVERVIEW)
            .accessible_name(name)
            .animate(SPRING)
            .key(&resident.key);
        let icon = if resident.windows.iter().any(|window| window.attention) {
            icon.foreground(paint::ACCENT_TEXT)
        } else {
            icon
        };
        if !workspace.active {
            let going = Message::Switcher(Event::Go(output.clone(), workspace.key().to_owned()));
            return icon.on_secondary_press(move |_, _| going.clone()).into();
        }
        let menu_of = Message::Switcher(Event::Menu(spot.clone(), resident.key.clone()));
        let icon = icon.on_secondary_press(move |_, _| menu_of.clone());
        if self.open.as_ref() != Some(spot) || self.switcher.menu.as_ref() != Some(&resident.key) {
            return icon.into();
        }
        let card = crate::motion::apply_card_pose(
            menu(app_menu(resident)),
            style.motion_style,
            crate::motion::SurfaceAnchor::Top,
            Spring::SWIFT,
        );
        icon.popover(Side::Bottom, card)
            .popover_offset(0.0, MENU_GAP)
            .on_popover_dismissed(Message::MenuClosed)
            .into()
    }

    fn residents(&self, windows: &[Window], output: &str, workspace: &Workspace) -> Vec<Resident> {
        if workspace.stream {
            return Vec::new();
        }
        let mut residents: Vec<Resident> = Vec::new();
        for window in windows {
            let on = window.workspace.as_ref().is_some_and(|(on, named)| {
                on == output && (named == &workspace.name || (named == "*" && workspace.active))
            });
            if !on || window.parent.is_some() {
                continue;
            }
            // A window without an app id stands for itself alone.
            let key = if window.app_id.is_empty() {
                format!("window:{}", window.id)
            } else {
                window.app_id.clone()
            };
            match residents.iter_mut().find(|resident| resident.key == key) {
                Some(resident) => resident.windows.push(window.clone()),
                None => residents.push(Resident {
                    app: self.shell.apps.for_app_id(&window.app_id),
                    key,
                    windows: vec![window.clone()],
                }),
            }
        }
        for resident in &mut residents {
            resident
                .windows
                .sort_by_key(|window| std::cmp::Reverse(window.last_active));
        }
        residents
    }

    pub(super) fn switcher_heard(&mut self, event: Event) -> bool {
        let shell = Rc::clone(&self.shell);
        let wayland = &shell.wayland;
        match event {
            Event::Pointed(output, name, opens) => {
                let target = Some((output, name));
                let looked = if opens {
                    let changed = self.switcher.looked_into != target;
                    self.switcher.looked_into.clone_from(&target);
                    changed
                } else {
                    false
                };
                let pointed = self.switcher.pointed != target;
                self.switcher.pointed = target;
                return looked || pointed;
            }
            Event::Unpointed(output, name) => {
                if self.switcher.pointed == Some((output, name)) {
                    self.switcher.pointed = None;
                    return true;
                }
                return false;
            }
            Event::Left(output) => {
                self.wheels.reset(&output);
                let on = |kept: &Option<(String, String)>| {
                    kept.as_ref().is_some_and(|(on, _)| *on == output)
                };
                let mut changed = false;
                if on(&self.switcher.looked_into) {
                    self.switcher.looked_into = None;
                    changed = true;
                }
                if on(&self.switcher.pointed) {
                    self.switcher.pointed = None;
                    changed = true;
                }
                return changed;
            }
            Event::Moved => return false,
            Event::Go(output, id) => {
                self.switcher.looked_into = None;
                dots::go_to(wayland, &output, &id);
            }
            Event::Focus(go, id) => {
                self.switcher.looked_into = None;
                self.menu_closed();
                if let Some((output, workspace_id)) = go {
                    dots::go_to(wayland, &output, &workspace_id);
                }
                wayland.activate(id);
            }
            Event::Menu(spot, key) => {
                self.open(spot);
                self.switcher.menu = Some(key);
            }
            Event::Close(windows) => {
                self.menu_closed();
                for window in windows {
                    wayland.close(window);
                }
            }
            Event::App(app_id, choice) => {
                self.menu_closed();
                let Some(app) = self.shell.apps.for_app_id(&app_id) else {
                    return true;
                };
                match choice {
                    AppChoice::NewWindow => apps::launch(&app, true),
                    AppChoice::Run(action) => apps::run_action(&app, &action),
                    AppChoice::Pin(_) => {}
                }
            }
            Event::Overview => meridian_control::tell("overview toggle"),
        }
        true
    }
}

fn segment(
    output: &str,
    workspace: &Workspace,
    body: View<Message>,
    opened: bool,
    opens: bool,
    extra_left: f32,
    tall: f32,
) -> View<Message> {
    let (on, id) = (output.to_owned(), workspace.key().to_owned());
    let rested = Message::Rested(on.clone(), id.clone());
    let segment = overlay![
        body.margin(Insets {
            top: 0.0,
            right: DOT_SIDES,
            bottom: 0.0,
            left: DOT_SIDES,
        })
        .align(Align::Center, Align::Center)
    ]
    .min_size(0.0, tall);
    // A dot is taken all along its room.
    let segment = if opened {
        segment
    } else {
        segment
            .on_press(Message::Switcher(Event::Go(on.clone(), id.clone())))
            .on_touch_press(OVERVIEW)
    };
    segment
        .margin(Insets {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: extra_left,
        })
        .on_hover(move |hover| {
            Message::Switcher(if hover {
                Event::Pointed(on.clone(), id.clone(), opens)
            } else {
                Event::Unpointed(on.clone(), id.clone())
            })
        })
        .spring_loaded(move |carried| {
            (!matches!(carried, DragData::Text(Some(_)))).then(|| rested.clone())
        })
        .animate(SPRING)
        .key(workspace.key())
        .into()
}

fn dot(workspace: &Workspace, holding: bool, long: bool, accent: Paint) -> View<Message> {
    let fill = if workspace.active || workspace.urgent {
        accent
    } else if holding {
        Paint::Foreground(HOLDING)
    } else {
        Paint::Foreground(EMPTY)
    };
    let width = if long { LONG } else { DOT };
    overlay(Vec::<View<Message>>::new())
        .min_size(width, DOT)
        .radius(DOT / 2.0)
        .pulses(workspace.urgent && !workspace.active)
        .background(fill)
        .clip()
        .animate(SPRING)
        .accessible_name(tr!("workspace-number", number = &workspace.name))
        .into()
}

fn capsule_width(apps: usize) -> f32 {
    let apps = apps as f32;
    2.0 * CAPSULE_SIDES + apps * ICON_ROOM + (apps - 1.0) * ICON_SPACING
}

fn app_menu(resident: &Resident) -> Vec<Vec<MenuItem<Message>>> {
    let focusing: Vec<MenuItem<Message>> = resident
        .windows
        .iter()
        .map(|window| {
            let title = if window.title.is_empty() {
                &window.app_id
            } else {
                &window.title
            };
            MenuItem::new(
                title.clone(),
                Message::Switcher(Event::Focus(None, window.id)),
            )
            .cut_short(MENU_ITEM_WIDTH)
        })
        .collect();
    let quit = if resident.windows.len() > 1 {
        tr!("quit-all-windows")
    } else {
        tr!("quit")
    };
    let ids = resident.windows.iter().map(|window| window.id).collect();
    let quitting = vec![MenuItem::new(quit, Message::Switcher(Event::Close(ids)))];
    let Some(app) = &resident.app else {
        return vec![focusing, quitting];
    };
    let app_id = resident.windows[0].app_id.clone();
    apps::app_menu_items(app, focusing, None, quitting, move |choice| {
        Message::Switcher(Event::App(app_id.clone(), choice))
    })
}
