//! The tool's bars: the one to choose the kind of shot with, and the one
//! to paint with.

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Insets, Paint, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    annotate::{Brush, COLORS, Size, brush_icon},
    empty, entry, icon, label, overlay, row,
    style::{Style, Tier},
    surface::WidgetMaterial,
};

use super::tool::{Message, Mode, Tool};
use crate::screenshot::Keep;

pub(super) const BAR_PAD_TOP: i32 = 14;
pub(super) const BAR_PAD_SIDE: i32 = 18;
pub(super) const BAR_PAD_BOTTOM: i32 = 20;
const BUTTON: f32 = 32.0;
const PADDING: f32 = 6.0;
const HEIGHT: f32 = BUTTON + 2.0 * PADDING;
const TOOL_SPACING: f32 = 6.0;
const PAINT_SPACING: f32 = 2.0;
const LABEL_SIDES: f32 = 14.0;
const SYMBOL: f32 = 16.0;
const SEPARATOR_SIDES: f32 = 4.0;
const SWATCH: f32 = 16.0;
pub(super) const TOOL_BAR_HEIGHT: i32 =
    (BUTTON + 2.0 * PADDING) as i32 + BAR_PAD_TOP + BAR_PAD_BOTTOM;
/// How big the paint bar is, without its shadow's room: its brushes,
/// colors, sizes, undo and redo, copy and save, and the lines between
/// them.
pub(super) const PAINT_BAR_SIZE: (i32, i32) = {
    let buttons = (Brush::ALL.len() + COLORS.len() + Size::ALL.len() + 4) as f32;
    let separators = 4.0;
    let gaps = buttons + separators - 1.0;
    (
        (2.0 * PADDING
            + buttons * BUTTON
            + separators * (1.0 + 2.0 * SEPARATOR_SIDES)
            + gaps * PAINT_SPACING) as i32,
        (BUTTON + 2.0 * PADDING) as i32,
    )
};

fn bar(buttons: Vec<View<Message>>, spacing: f32) -> View<Message> {
    overlay![row(buttons).spacing(spacing).margin(Insets::all(PADDING))]
        .radius(meridian_toolkit::style::control_radius(HEIGHT))
        .part(Tier::Bar)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            top: BAR_PAD_TOP as f32,
            right: BAR_PAD_SIDE as f32,
            bottom: BAR_PAD_BOTTOM as f32,
            left: BAR_PAD_SIDE as f32,
        })
        .into()
}

fn button(content: View<Message>, sides: f32, checked: bool, pressed: Message) -> View<Message> {
    overlay![
        content
            .margin(Insets {
                top: 0.0,
                right: sides,
                bottom: 0.0,
                left: sides,
            })
            .align(Align::Center, Align::Center)
    ]
    .min_size(BUTTON, BUTTON)
    .radius_within(meridian_toolkit::style::control_radius(HEIGHT), PADDING)
    .bar_control(true, checked)
    .focusable(false)
    .on_press(pressed)
    .into()
}

fn symbol_button(name: &str, tooltip: String, checked: bool, pressed: Message) -> View<Message> {
    button(icon(name, SYMBOL).into(), 0.0, checked, pressed).tooltip(tooltip)
}

fn separator(sides: f32) -> View<Message> {
    empty()
        .min_size(1.0, 0.0)
        .background(Paint::Foreground(0.15))
        .margin(Insets {
            top: 6.0,
            right: sides,
            bottom: 6.0,
            left: sides,
        })
}

pub(super) fn tool_bar(tool: &Tool) -> View<Message> {
    let video = tool.video;
    let mut buttons = vec![
        symbol_button(
            "camera-photo-symbolic",
            tr!("screenshot"),
            !video,
            Message::Video(false),
        ),
        symbol_button(
            "camera-video-symbolic",
            tr!("screen-recording"),
            video,
            Message::Video(true),
        ),
        separator(0.0),
    ];
    for mode in Mode::ALL {
        let name = match mode {
            Mode::Selection => tr!("selection"),
            Mode::Window => tr!("window"),
            Mode::Screen => tr!("screen"),
        };
        buttons.push(button(
            label(name).into(),
            LABEL_SIDES,
            tool.mode == mode,
            Message::Mode(mode),
        ));
    }
    if video {
        buttons.push(symbol_button(
            "audio-speakers-symbolic",
            tr!("record-system-sound"),
            tool.system_sound,
            Message::SystemSound,
        ));
        buttons.push(symbol_button(
            "audio-input-microphone-symbolic",
            tr!("record-the-microphone"),
            tool.microphone,
            Message::Microphone,
        ));
    } else {
        buttons.push(symbol_button(
            "input-mouse-symbolic",
            tr!("show-pointer"),
            tool.pointer,
            Message::ShowPointer,
        ));
    }
    let (name, tooltip) = if video {
        ("media-record-symbolic", tr!("start-recording"))
    } else {
        ("camera-photo-symbolic", tr!("take-screenshot"))
    };
    // The colors of the bar's, the other way round.
    let ready = tool.capturable();
    let (background, foreground) = capture_button_colors(ready);
    buttons.push(
        overlay![icon(name, SYMBOL).align(Align::Center, Align::Center)]
            .min_size(BUTTON, BUTTON)
            .radius_within(meridian_toolkit::style::control_radius(HEIGHT), PADDING)
            .background(background)
            .foreground(foreground)
            .focusable(false)
            .enabled(ready)
            .tooltip(tooltip)
            .on_press(Message::Take(Keep::Both))
            .into(),
    );
    buttons.push(symbol_button(
        "window-close-symbolic",
        tr!("close"),
        false,
        Message::Close,
    ));
    bar(buttons, TOOL_SPACING)
}

fn bar_foreground(style: &Style) -> [f32; 4] {
    if style.glass {
        style.glass(Tier::Bar).foreground
    } else {
        style.card.foreground
    }
}

fn capture_button_colors(ready: bool) -> (Paint, Paint) {
    let background = if ready {
        Paint::styled(|style| Paint::Color(bar_foreground(style)))
    } else {
        Paint::styled(|style| {
            let fg = bar_foreground(style);
            Paint::Color([fg[0], fg[1], fg[2], fg[3] * 0.3])
        })
    };
    let foreground = Paint::styled(|style| {
        Paint::Color(if style.glass {
            if style.glass_dark_ink() {
                [1.0, 1.0, 1.0, 1.0]
            } else {
                [
                    0x12 as f32 / 255.0,
                    0x12 as f32 / 255.0,
                    0x12 as f32 / 255.0,
                    1.0,
                ]
            }
        } else {
            style.card.background
        })
    });
    (background, foreground)
}

pub(super) fn paint_bar(tool: &Tool) -> View<Message> {
    let mut buttons: Vec<View<Message>> = Brush::ALL
        .into_iter()
        .map(|brush| {
            let (name, key) = match brush {
                Brush::Pen => (tr!("pen"), "P"),
                Brush::Highlighter => (tr!("highlighter"), "H"),
                Brush::Arrow => (tr!("arrow"), "A"),
                Brush::Box => (tr!("box"), "B"),
                Brush::Text => (tr!("text"), "T"),
                Brush::Redact => (tr!("hide"), "R"),
                Brush::Step => (tr!("numbered-step"), "N"),
            };
            button(
                meridian_toolkit::with_style(move |style| brush_icon(brush, bar_foreground(style))),
                0.0,
                tool.brush == Some(brush),
                Message::Brush(brush),
            )
            .tooltip(format!("{name} ({key})"))
        })
        .collect();
    buttons.push(separator(SEPARATOR_SIDES));
    for (index, palette) in COLORS.into_iter().enumerate() {
        let swatch = empty()
            .min_size(SWATCH, SWATCH)
            .radius(meridian_toolkit::style::control_radius(SWATCH))
            .background(palette.color)
            .border(1.0, Paint::Foreground(0.3));
        buttons.push(
            button(swatch, 0.0, tool.color == index, Message::Color(index))
                .tooltip(color_label(palette.name)),
        );
    }
    buttons.push(separator(SEPARATOR_SIDES));
    for size in Size::ALL {
        let name = match size {
            Size::Small => tr!("thin"),
            Size::Medium => tr!("medium"),
            Size::Large => tr!("thick"),
        };
        let dot = empty()
            .min_size(size.dot(), size.dot())
            .radius(size.dot() / 2.0)
            .background(Paint::Foreground(1.0));
        buttons.push(button(dot, 0.0, tool.size == size, Message::Size(size)).tooltip(name));
    }
    buttons.push(separator(SEPARATOR_SIDES));
    let ready = tool.capturable();
    let action = |name: &str, tooltip: String, sensitive: bool, pressed: Message| {
        button(icon(name, SYMBOL).into(), 0.0, false, pressed)
            .tooltip(tooltip)
            .enabled(sensitive)
    };
    buttons.extend([
        action(
            "edit-undo-symbolic",
            tr!("undo-ctrl-z"),
            tool.undoable(),
            Message::Undo,
        ),
        action(
            "edit-redo-symbolic",
            tr!("redo-ctrl-shift-z"),
            tool.redoable(),
            Message::Redo,
        ),
        separator(SEPARATOR_SIDES),
        action(
            "edit-copy-symbolic",
            tr!("copy-ctrl-c"),
            ready,
            Message::Take(Keep::Copy),
        ),
        action(
            "document-save-symbolic",
            tr!("save-ctrl-s"),
            ready,
            Message::Take(Keep::Save),
        ),
    ]);
    bar(buttons, PAINT_SPACING).align(Align::Start, Align::Start)
}

pub(super) fn text_field(text: &str) -> View<Message> {
    overlay![
        entry(text)
            .placeholder(tr!("text"))
            .on_input(Message::Typed)
            .on_submit(Message::Write)
            .focus_on_show()
            .min_size(180.0, 0.0)
    ]
    .margin(Insets::all(PADDING))
    .into()
}

fn color_label(name: &str) -> String {
    match name {
        "red" => tr!("red"),
        "yellow" => tr!("yellow"),
        "green" => tr!("green"),
        "blue" => tr!("blue"),
        _ => tr!("black"),
    }
}
