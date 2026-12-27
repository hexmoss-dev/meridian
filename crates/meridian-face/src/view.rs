use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, Keysym, Spring, View, Weight, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, avatar, battery,
    canvas::{DropShadow, Point},
    column, empty, icon, label, overlay, paint, password_entry, radio, row, spinner, stack,
    style::Tier,
    surface::{Output, WidgetMaterial},
};

use crate::{
    Face, ICON, Leave, Line, Menu, Part, Parts, Power, SPACING, Said,
    keypad::{self, SWITCH},
    look::{BACKDROP, DIM, FOREGROUND, menu, menu_row},
};

const TOP_MARGIN: f32 = 72.0;
const BOTTOM_MARGIN: f32 = 56.0;
const AVATAR: f32 = 108.0;
const ENTRY: [f32; 2] = [308.0, 40.0];
const ENTRY_SIDE: f32 = 14.0;
const LAYOUT: f32 = 40.0;
const LAYOUT_GAP: f32 = 8.0;
/// The line under the password, always as tall, so that the prompt does
/// not jump when something shows on it.
const LINE: f32 = 32.0;
const MENU_GAP: f32 = 8.0;
/// How far the corner keeps from the monitor's edges.
const CORNER_MARGIN: f32 = 24.0;
const CAPSULE_ROOM: f32 = 3.0;
const ROUND: f32 = 34.0;
const CORNER_HEIGHT: f32 = ROUND + 2.0 * CAPSULE_ROOM;
const CLOCK_FONT: Font = Font::BODY.weight(Weight::LIGHT).pixel_size(96.0).tabular();
const DATE_FONT: Font = Font::BODY.weight(Weight::MEDIUM).pixel_size(20.0);
const NAME_FONT: Font = Font::HEADING.size(15.0);
const LAYOUT_FONT: Font = Font::BODY.weight(Weight::SEMI_BOLD);
const BATTERY_FONT: Font = Font::BODY.tabular();
const PEEK: f32 = 0.7;
const CAPS_LOCK: f32 = 0.3;

impl Face {
    /// The face on `output`, in `style`, with `parts` on it; what it says
    /// going to the component as `wrap` makes messages of it.
    pub fn view<M: Clone + 'static>(
        &self,
        output: &Output,
        wrap: fn(Said) -> M,
        parts: Parts<M>,
    ) -> View<M> {
        let lift = if self.keys.output.as_deref() == Some(output.name.as_str()) {
            self.keys.height.max(0) as f32
        } else {
            0.0
        };
        let open = self
            .menu
            .as_ref()
            .filter(|(on, _)| *on == output.name)
            .map(|(_, menu)| *menu);
        let prompt = self.prompt(output, open, wrap);
        let bottom = match parts.people {
            Some(people) => stack(parts.showing_people, [prompt.key(false), people.key(true)])
                .crossfade(Spring::QUICK)
                .into(),
            None => prompt,
        };
        let mut layers = vec![
            empty()
                .background(BACKDROP)
                .on_double_tap(wrap(Said::DoubleTapped))
                .key(Part::Backdrop),
        ];
        layers.extend(parts.backdrop.map(|backdrop| backdrop.key(Part::Picture)));
        // The prompt keeps to the foot, and the top fades away where there
        // is not room for both: above the on-screen keys, or over a number
        // pad.
        let room = output.height as f32 - TOP_MARGIN - BOTTOM_MARGIN - lift;
        let crowded = self
            .heights
            .get(&output.name)
            .is_some_and(|[top, prompt]| top + prompt > room);
        let sized = |top: bool| {
            let output = output.name.clone();
            move |_, height| {
                wrap(Said::Sized {
                    output: output.clone(),
                    top,
                    height,
                })
            }
        };
        layers.push(
            overlay![
                self.top(parts.cards)
                    .on_sized(sized(true))
                    .opacity(if crowded { 0.0 } else { 1.0 })
                    .animate(Spring::SMOOTH)
                    .enabled(!crowded)
                    .align(Align::Center, Align::Start),
                bottom
                    .on_sized(sized(false))
                    .align(Align::Center, Align::End),
            ]
            .margin(Insets {
                top: TOP_MARGIN,
                bottom: BOTTOM_MARGIN + lift,
                ..Insets::default()
            })
            .key(Part::Content)
            .into(),
        );
        if self.menu.is_some() {
            layers.push(empty().on_press(wrap(Said::DismissMenu)).key(Part::Dismiss));
        }
        if open == Some(Menu::Layouts) {
            layers.push(self.layouts_menu(wrap, lift).key(Part::Layouts));
        }
        if let Some(menu) = self.corner_menu(open, wrap, lift) {
            layers.push(menu.key(Part::Menu));
        }
        layers.push(self.corner(output, open, wrap, lift).key(Part::Corner));
        if let Some(drawn) = parts.curtain {
            layers.push(
                empty()
                    .background([0.0, 0.0, 0.0, 1.0])
                    .opacity(if drawn { 1.0 } else { 0.0 })
                    .animate(Spring::SMOOTH)
                    .key(Part::Curtain),
            );
        }
        let output = output.name.clone();
        overlay(layers)
            .foreground(FOREGROUND)
            .on_key(move |struck| {
                (struck.keysym == Keysym::Escape && !struck.repeat).then(|| {
                    wrap(Said::Escape {
                        output: output.clone(),
                        pressed: struck.pressed,
                    })
                })
            })
            .into()
    }

    fn top<M>(&self, cards: Vec<View<M>>) -> View<M> {
        let shadowed = |text: &str, font: Font, y: f32, blur: f32, alpha: f32| {
            label(text)
                .font(font)
                .align(Align::Center, Align::Start)
                .drop_shadow(DropShadow {
                    offset: Point { x: 0.0, y },
                    blur,
                    color: [0.0, 0.0, 0.0, alpha],
                })
        };
        let (time, date) = &self.time;
        column![
            shadowed(time, CLOCK_FONT, 2.0, 12.0, 0.25),
            shadowed(date, DATE_FONT, 1.0, 6.0, 0.3),
            ..cards,
        ]
        .spacing(SPACING)
        .into()
    }

    fn prompt<M: Clone + 'static>(
        &self,
        output: &Output,
        open: Option<Menu>,
        wrap: fn(Said) -> M,
    ) -> View<M> {
        let name = overlay![
            label(&self.name)
                .font(NAME_FONT)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    top: 5.0,
                    right: 10.0,
                    bottom: 5.0,
                    left: 10.0,
                })
        ]
        .min_size(0.0, ROUND)
        .radius(6.0)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            bottom: 4.0,
            ..Insets::default()
        });
        let name = if self.pickable {
            name.flat_control()
                .on_press(wrap(Said::Person))
                .focusable(false)
        } else {
            name
        };
        let password = match self.pin {
            Some(length) => keypad::pin_field(
                length,
                self.password.as_str().len(),
                |inside| self.pill(inside),
                wrap,
            ),
            None => self.password_field(wrap),
        };
        let typing = if self.layouts.names.len() > 1 && self.pin.is_none() {
            let shown = self.layouts.active.saturating_sub(1);
            let short = self.layouts.short.get(shown).map_or("", String::as_str);
            let layout_name = self
                .layouts
                .names
                .get(shown)
                .cloned()
                .unwrap_or_else(|| tr!("keyboard-layout"));
            let layout_radius = meridian_toolkit::style::control_radius(LAYOUT);
            let inner_size = LAYOUT - 2.0 * CAPSULE_ROOM;
            let face = overlay![
                label(short)
                    .font(LAYOUT_FONT)
                    .align(Align::Center, Align::Center)
            ]
            .min_size(inner_size, inner_size)
            .radius_within(layout_radius, CAPSULE_ROOM)
            .bar_control(true, open == Some(Menu::Layouts))
            .accessible_name(layout_name)
            .on_press(wrap(Said::Toggle {
                output: output.name.clone(),
                menu: Menu::Layouts,
            }))
            .focusable(false)
            .margin(Insets::all(CAPSULE_ROOM));
            let button = overlay![face]
                .min_size(LAYOUT, LAYOUT)
                .radius(layout_radius)
                .part(Tier::Bar)
                .align(Align::Start, Align::Center)
                .margin(Insets {
                    left: LAYOUT_GAP,
                    ..Insets::default()
                })
                .key("face-layout-pill");
            // As wide on the other side, so that the password stays in the
            // middle.
            row![empty().min_size(LAYOUT + LAYOUT_GAP, 0.0), password, button].into()
        } else {
            password
        };
        let line = self.hint_line();
        let pad = (self.pin.is_some() && self.touchscreen)
            .then(|| keypad::number_pad(self.disabled, wrap));
        column![
            avatar(&self.name, AVATAR)
                .when_some(self.picture.as_deref(), meridian_toolkit::Avatar::picture),
            name,
            typing.align(Align::Center, Align::Start),
            line,
            ..pad,
            ..keypad::switch_entry(self.pin, self.pin_offered, wrap),
        ]
        .spacing(SPACING)
        .into()
    }

    fn hint_line<M: 'static>(&self) -> View<M> {
        let hint = if self.caps_lock && self.pin.is_none() {
            tr!("caps-lock-is-on")
        } else {
            self.hint.clone()
        };
        let (shown, status) = match &self.line {
            Line::Hint => (0, ""),
            Line::Busy => (1, ""),
            Line::Status(status) => (2, status.as_str()),
        };
        stack(
            shown,
            [
                label(hint)
                    .wrap()
                    .opacity(DIM)
                    .align(Align::Center, Align::Center)
                    .key(0)
                    .into(),
                spinner().key(1),
                label(status)
                    .wrap()
                    .color(paint::ERROR_TEXT)
                    .align(Align::Center, Align::Center)
                    .key(2)
                    .into(),
            ],
        )
        .min_size(0.0, LINE)
        .margin(Insets {
            top: SPACING,
            ..Insets::default()
        })
        .into()
    }

    fn password_field<M: Clone + 'static>(&self, wrap: fn(Said) -> M) -> View<M> {
        let revealed = self.revealed || !self.secret;
        let mut inside: Vec<View<_>> = vec![
            password_entry(&self.password)
                .placeholder(&self.placeholder)
                .show_password(revealed)
                .on_password_input(move |text| wrap(Said::Typed(text)))
                .on_submit(wrap(Said::Submitted))
                .autofocus()
                .expand_width()
                .align(Align::Fill, Align::Center)
                .into(),
        ];
        if self.secret && self.caps_lock && !self.disabled && self.pin.is_none() {
            inside.push(
                icon("caps-lock-symbolic", ICON)
                    .opacity(CAPS_LOCK)
                    .align(Align::Center, Align::Center)
                    .into(),
            );
        }
        if self.secret && self.pin.is_none() {
            let peek = if revealed {
                "view-conceal-symbolic"
            } else {
                "view-reveal-symbolic"
            };
            inside.push(
                icon(peek, ICON)
                    .opacity(PEEK)
                    .accessible_name(tr!("show-text"))
                    .toggled(revealed)
                    .on_press(wrap(Said::Reveal))
                    .focusable(false)
                    .align(Align::Center, Align::Center)
                    .into(),
            );
        }
        self.pill(
            row(inside)
                .spacing(SPACING)
                .margin(Insets {
                    right: ENTRY_SIDE,
                    left: ENTRY_SIDE,
                    ..Insets::default()
                })
                .into(),
        )
        .key("face-password-pill")
    }

    fn pill<M: Clone + 'static>(&self, inside: View<M>) -> View<M> {
        let radius = meridian_toolkit::style::control_radius(ENTRY[1]);
        overlay![inside]
            .min_size(ENTRY[0], ENTRY[1])
            .radius(radius)
            .part(Tier::Bar)
            .focus_within()
            .refused(self.refusals)
            .enabled(!self.disabled)
            .into()
    }

    fn layouts_menu<M: Clone + 'static>(&self, wrap: fn(Said) -> M, lift: f32) -> View<M> {
        let shown = self.layouts.active.saturating_sub(1);
        let rows = self.layouts.names.iter().enumerate().map(|(index, name)| {
            menu_row(
                row![
                    radio(index == shown),
                    label(name).align(Align::Start, Align::Center),
                ]
                .spacing(4.0)
                .into(),
            )
            .flat_control()
            .on_press(wrap(Said::Layout(index)))
        });
        // Centered on the layout's button, which is beside the password,
        // which is in the middle.
        let middle = ENTRY[0] / 2.0 + LAYOUT_GAP + LAYOUT / 2.0;
        menu(rows.collect())
            .align(Align::Center, Align::End)
            .margin(Insets {
                left: 2.0 * middle,
                bottom: BOTTOM_MARGIN
                    + lift
                    + LINE
                    + 2.0 * SPACING
                    + ENTRY[1]
                    + MENU_GAP
                    + if self.pin_offered {
                        SWITCH + SPACING
                    } else {
                        0.0
                    },
                ..Insets::default()
            })
    }

    fn corner<M: Clone + 'static>(
        &self,
        output: &Output,
        open: Option<Menu>,
        wrap: fn(Said) -> M,
        lift: f32,
    ) -> View<M> {
        let toggle = |menu: Menu| {
            wrap(Said::Toggle {
                output: output.name.clone(),
                menu,
            })
        };
        let capsule_radius = meridian_toolkit::style::control_radius(CORNER_HEIGHT);
        let mut buttons: Vec<View<_>> = Vec::new();
        if let Some(level) = &self.battery {
            buttons.push(
                row![
                    battery(&level.charge, ICON).align(Align::Center, Align::Center),
                    label(format!("{} %", level.percentage.round()))
                        .font(BATTERY_FONT)
                        .align(Align::Start, Align::Center),
                ]
                .spacing(4.0)
                .align(Align::Start, Align::Center)
                .margin(Insets {
                    left: 8.0,
                    right: 4.0,
                    ..Insets::default()
                })
                .into(),
            );
        }
        if self.desktops.len() > 1 {
            let name = self.desktops.get(self.desktop).map_or("", String::as_str);
            let desktop = overlay![
                row![
                    label(name).align(Align::Start, Align::Center),
                    icon("pan-up-symbolic", ICON).align(Align::Center, Align::Center),
                ]
                .spacing(SPACING)
                .margin(Insets {
                    right: 12.0,
                    left: 12.0,
                    ..Insets::default()
                })
            ]
            .min_size(0.0, ROUND)
            .radius_within(capsule_radius, CAPSULE_ROOM)
            .bar_control(true, open == Some(Menu::Desktops))
            .on_press(toggle(Menu::Desktops))
            .focusable(false)
            .align(Align::Start, Align::Center);
            buttons.push(desktop.into());
        }
        if self.keys.available {
            buttons.push(
                round(
                    "input-keyboard-symbolic",
                    tr!("on-screen-keyboard"),
                    capsule_radius,
                    false,
                )
                .on_press(wrap(Said::Keys)),
            );
        }
        buttons.push(
            round(
                "system-shutdown-symbolic",
                tr!("power"),
                capsule_radius,
                open == Some(Menu::Power),
            )
            .on_press(toggle(Menu::Power)),
        );
        overlay![row(buttons).spacing(4.0).margin(Insets::all(CAPSULE_ROOM))]
            .min_size(0.0, CORNER_HEIGHT)
            .radius(capsule_radius)
            .part(Tier::Bar)
            .align(Align::End, Align::End)
            .margin(Insets {
                right: CORNER_MARGIN,
                bottom: CORNER_MARGIN + lift,
                ..Insets::default()
            })
            .into()
    }

    fn corner_menu<M: Clone + 'static>(
        &self,
        open: Option<Menu>,
        wrap: fn(Said) -> M,
        lift: f32,
    ) -> Option<View<M>> {
        let menu = match open {
            Some(Menu::Desktops) => Some(menu(
                self.desktops
                    .iter()
                    .enumerate()
                    .map(|(index, name)| {
                        menu_row(
                            row![
                                radio(index == self.desktop),
                                label(name).align(Align::Start, Align::Center),
                            ]
                            .spacing(4.0)
                            .into(),
                        )
                        .flat_control()
                        .on_press(wrap(Said::Desktop(index)))
                    })
                    .collect(),
            )),
            Some(Menu::Power) => {
                let mut leaving = vec![Leave::Suspend];
                if self.power == Power::All {
                    leaving.extend([Leave::Restart, Leave::PowerOff]);
                }
                Some(menu(
                    leaving
                        .into_iter()
                        .map(|leave| {
                            menu_row(
                                label(leave.label())
                                    .align(Align::Center, Align::Center)
                                    .into(),
                            )
                            .min_size(0.0, 36.0)
                            .flat_control()
                            .on_press(wrap(Said::Leave(leave)))
                        })
                        .collect(),
                ))
            }
            Some(Menu::Layouts) | None => None,
        };
        menu.map(|menu| {
            menu.align(Align::End, Align::End).margin(Insets {
                right: CORNER_MARGIN,
                bottom: CORNER_MARGIN + lift + CORNER_HEIGHT + MENU_GAP,
                ..Insets::default()
            })
        })
    }
}

fn round<M>(name: &str, accessible: String, capsule_radius: f32, open: bool) -> View<M> {
    overlay![icon(name, ICON).align(Align::Center, Align::Center)]
        .min_size(ROUND, ROUND)
        .radius_within(capsule_radius, CAPSULE_ROOM)
        .bar_control(true, open)
        .accessible_name(accessible)
        .focusable(false)
        .align(Align::Start, Align::Center)
        .into()
}
