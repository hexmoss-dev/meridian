//! Along the top of the plate: Modes (opening layout modes, floating width
//! presets, Extra Keys, and Resize), Emoji, Clipboard, a center lane (the
//! floating drag handle, or word candidates when word assistance is enabled
//! and active), and Hide. While resizing, Reset and Done replace the bar.
//! Beside one-handed keys, buttons return to full width or swap sides.

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Drag, DragPhase, Finger, Insets, Paint, Side as PopoverSide, Spring, View, Widget,
    WidgetInput, WidgetLayout, WidgetLook, column, empty, icon, label, overlay, paint, row, stack,
    style::Tier, surface::WidgetMaterial,
};

use super::{
    Keys, Message, Shown,
    look::{self, TOOL_SPACING, TOOL_WIDTH, tool, worded},
    place::{FLOATING_COMPACT, FLOATING_WIDE, FLOATING_WIDTH, Grip, Resize},
};
use crate::kept::{Mode, Side};

/// How tall the toolbar is, and the room under it and at its ends.
pub const TOOLBAR_HEIGHT: f32 = 36.0;
pub const TOOLBAR_BELOW: f32 = 2.0;
const TOOLBAR_ENDS: f32 = 3.0;
/// How many buttons it has, and so how wide it is at least.
const TOOLS: f32 = 4.0;
pub const TOOLBAR_WIDTH: f32 = TOOLS * TOOL_WIDTH + TOOLS * TOOL_SPACING + 2.0 * TOOLBAR_ENDS;
/// Horizontal inset from the inner plate left edge to the floating drag handle
/// (`TOOLBAR_ENDS` plus Modes, Emoji, and Clipboard).
pub(super) const HANDLE_LEFT_INSET: f32 = TOOLBAR_ENDS + 3.0 * (TOOL_WIDTH + TOOL_SPACING);
const SWIPE_DOWN: f32 = 60.0;
const MODE_HEIGHT: f32 = 32.0;
const MENU_PADDING: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Bar {
    Tools,
    Resizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Modes,
    Emoji,
    Clipboard,
    ExtraKeys,
    Hide,
}

impl Keys {
    pub(super) fn use_tool(&mut self, tool: Tool) {
        if self.restricted() && !matches!(tool, Tool::Emoji | Tool::Hide) {
            return;
        }
        match tool {
            Tool::Modes => self.modes_open = !self.modes_open,
            Tool::Emoji => self.turn_to(Shown::Emoji),
            Tool::Clipboard => self.turn_to(Shown::Clipboard),
            Tool::ExtraKeys => {
                self.modes_open = false;
                self.kept.set_extra_keys(!self.kept.extras().keys);
            }
            Tool::Hide => meridian_control::tell("on-screen-keyboard off"),
        }
    }

    pub(super) fn toolbar_view(&self) -> View<Message> {
        let tools = self.tools_row();
        let resizing = row![
            worded(&tr!("reset"), Message::Resize(Resize::Reset), false),
            empty().expand_width(),
            worded(&tr!("done"), Message::Resize(Resize::Done), true),
        ]
        .spacing(TOOL_SPACING)
        .key(Bar::Resizing);
        let shown = if self.resizing {
            Bar::Resizing
        } else {
            Bar::Tools
        };
        let bar = stack(shown, [tools, resizing.into()])
            .crossfade(Spring::QUICK)
            .min_size(0.0, TOOLBAR_HEIGHT)
            .margin(Insets {
                top: 0.0,
                right: TOOLBAR_ENDS,
                bottom: TOOLBAR_BELOW,
                left: TOOLBAR_ENDS,
            });
        if self.mode == Mode::Floating {
            bar.into()
        } else {
            bar.on_drag_along(Axis::Down, Message::ToolbarDragged)
                .into()
        }
    }

    fn tools_row(&self) -> View<Message> {
        let emoji = tool(
            "face-smile-symbolic",
            tr!("emoji"),
            Message::Tool(Tool::Emoji),
            self.shown == Shown::Emoji,
        );
        let hide = tool(
            "go-down-symbolic",
            tr!("hide"),
            Message::Tool(Tool::Hide),
            false,
        );
        if self.restricted() {
            return row([emoji, empty().expand_width(), hide])
                .spacing(TOOL_SPACING)
                .key(Bar::Tools)
                .into();
        }
        let mut modes = tool(
            "input-keyboard-symbolic",
            tr!("keyboard-mode"),
            Message::Tool(Tool::Modes),
            self.modes_open,
        );
        if self.modes_open {
            modes = modes
                .popover(PopoverSide::Top, self.modes_menu())
                .on_popover_dismissed(Message::ModesDismissed);
        }
        let clipboard = tool(
            "edit-paste-symbolic",
            tr!("clipboard-history"),
            Message::Tool(Tool::Clipboard),
            self.shown == Shown::Clipboard,
        );
        let center: View<Message> = if let Some(strip) = &self.strip {
            strip.view().expand_width()
        } else if self.mode == Mode::Floating {
            drag_handle()
        } else {
            empty().expand_width()
        };
        row([modes, emoji, clipboard, center, hide])
            .spacing(TOOL_SPACING)
            .key(Bar::Tools)
            .into()
    }

    fn modes_menu(&self) -> View<Message> {
        let mut items: Vec<View<Message>> = Mode::ALL
            .into_iter()
            .map(|mode| {
                let (name, text) = match mode {
                    Mode::Docked => ("input-keyboard-symbolic", tr!("docked")),
                    Mode::Centred => ("format-justify-center-symbolic", tr!("centred")),
                    Mode::Floating => ("keyboard-floating-symbolic", tr!("floating")),
                    Mode::Split => ("view-dual-symbolic", tr!("split")),
                    Mode::OneHanded => ("sidebar-show-right-symbolic", tr!("one-handed")),
                };
                menu_item(name, text, Message::Mode(mode), mode == self.mode)
            })
            .collect();
        if self.mode == Mode::Floating {
            items.push(floating_width_presets(self.floating_width()));
        }
        items.push(menu_item(
            "utilities-terminal-symbolic",
            tr!("extra-keys"),
            Message::Tool(Tool::ExtraKeys),
            self.extras.keys,
        ));
        items.push(menu_item(
            "zoom-fit-best-symbolic",
            tr!("resize"),
            Message::Resize(Resize::Start),
            false,
        ));
        column![column(items).margin(Insets::all(MENU_PADDING))]
            .part(Tier::Menu)
            .radius(look::CARD_RADIUS)
            .into()
    }

    pub(super) fn side_view(&self) -> View<Message> {
        let swap = match self.one_handed_side {
            Side::Right => "go-previous-symbolic",
            Side::Left => "go-next-symbolic",
        };
        column![
            tool(
                "view-fullscreen-symbolic",
                tr!("full-width"),
                Message::Mode(Mode::Docked),
                false,
            ),
            tool(swap, tr!("other-side"), Message::SwapSides, false),
        ]
        .spacing(12.0)
        .align(Align::Center, Align::Center)
        .expand()
        .into()
    }
}

fn floating_width_presets(current: i32) -> View<Message> {
    row([
        (tr!("compact"), FLOATING_COMPACT),
        (tr!("default"), FLOATING_WIDTH),
        (tr!("wide"), FLOATING_WIDE),
    ]
    .into_iter()
    .map(|(label_text, width)| {
        let button = overlay![
            label(label_text)
                .font(look::font(13.0))
                .align(Align::Center, Align::Center)
                .margin(Insets::x(8.0))
        ]
        .min_size(0.0, MODE_HEIGHT)
        .expand_width()
        .radius(look::KEY_RADIUS)
        .flat_control()
        .on_press(Message::FloatingWidth(width));
        if current == width {
            button.foreground(paint::ACCENT_TEXT)
        } else {
            button
        }
    }))
    .spacing(4.0)
    .homogeneous()
    .into()
}

fn menu_item(name: &str, text: String, message: Message, active: bool) -> View<Message> {
    let item = overlay![
        row![icon(name, 16.0), label(text)]
            .spacing(12.0)
            .margin(Insets {
                top: 0.0,
                right: 16.0,
                bottom: 0.0,
                left: 12.0,
            })
            .align(Align::Start, Align::Center)
    ]
    .min_size(0.0, MODE_HEIGHT)
    .radius(meridian_toolkit::style::control_radius(MODE_HEIGHT))
    .flat_control()
    .on_press(message);
    if active {
        item.foreground(paint::ACCENT_TEXT).into()
    } else {
        item.into()
    }
}

fn drag_handle() -> View<Message> {
    overlay![
        empty()
            .min_size(52.0, 5.0)
            .radius(meridian_toolkit::style::control_radius(5.0))
            .background(Paint::Foreground(0.3))
            .align(Align::Center, Align::Center)
    ]
    .expand_width()
    .min_size(0.0, 32.0)
    .on_touch(|touch| Some(Message::Grip(Grip::Handle, touch)))
    .into()
}

pub(super) fn dragged(drag: Drag) {
    if drag.finger != Finger::Pointer
        && drag.phase == DragPhase::Ended
        && drag.dy > SWIPE_DOWN
        && drag.dy > 2.0 * drag.dx.abs()
    {
        meridian_control::tell("on-screen-keyboard off");
    }
}
