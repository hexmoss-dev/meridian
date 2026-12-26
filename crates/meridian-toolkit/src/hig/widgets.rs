use super::{Cited, number, px, share, spring_named};
use std::fs;

pub(super) fn collect(cited: &mut Cited) {
    layout(cited);
    form(cited);
    scrollbar(cited);
    sidebar(cited);
    roundness(cited);
    controls(cited);
    containers(cited);
    pill(cited);
    room(cited);
}

fn layout(cited: &mut Cited) {
    use crate::{app_window as window, navigation, preferences as page};
    cited.value(
        "toolbar",
        "How tall a page's toolbar is",
        px(window::TOOLBAR),
    );
    cited.value(
        "toolbar-sides",
        "Room at the toolbar's ends, and over and under its pills",
        px(window::TOOLBAR_SIDES),
    );
    cited.value(
        "toolbar-spacing",
        "Room between what is on the toolbar",
        px(window::TOOLBAR_SPACING),
    );
    cited.value(
        "toolbar-middle-least",
        "How wide a toolbar's title or path stays while actions can still leave it",
        px(crate::app_window::MIDDLE_LEAST),
    );
    cited.value(
        "bottom-bar-inset",
        "How far a floating bottom navigation bar sits above a window's bottom",
        px(window::BOTTOM_BAR_INSET),
    );
    cited.value(
        "toolbar-relocation-hysteresis",
        "Extra width a toolbar needs before a relocated control returns to the top",
        px(window::RELOCATION_HYSTERESIS),
    );
    cited.value(
        "split-width",
        "From how wide a window shows its panel beside its page",
        px(window::SPLIT_WIDTH),
    );
    cited.table(
        "panel-widths",
        &["Panel", "Share of the window", "Least", "Most"],
        &[
            vec![
                "Sidebar".to_owned(),
                share(window::SIDEBAR_SHARE),
                px(window::SIDEBAR_LEAST),
                px(window::SIDEBAR_MOST),
            ],
            vec![
                "List".to_owned(),
                share(window::LIST_SHARE),
                px(window::LIST_LEAST),
                px(window::LIST_MOST),
            ],
        ],
    );
    cited.value(
        "page-least",
        "How wide a page stays beside a docked info sidebar",
        px(window::PAGE_LEAST),
    );
    cited.value(
        "corner-room",
        "How far what floats in a window's corner is from it",
        px(navigation::CORNER_ROOM),
    );
    cited.value(
        "capsule-room",
        "Room inside a capsule round its buttons, and between them",
        px(navigation::CAPSULE_ROOM),
    );
    cited.value(
        "capsule",
        "How tall a capsule is, as each pill on a toolbar is",
        px(navigation::CAPSULE),
    );
    cited.value(
        "content-most",
        "How wide a page's column of sections grows at most",
        px(page::PAGE_MOST),
    );
    cited.value(
        "section-spacing",
        "Room between a page's sections, and at its top and bottom",
        px(page::PAGE_SPACING),
    );
    cited.value("page-sides", "Room at a page's sides", px(page::PAGE_SIDES));
    cited.value(
        "narrow-page-sides",
        "Room at a page's sides in a narrow window",
        px(page::NARROW_PAGE_SIDES),
    );
    cited.value(
        "in-section-spacing",
        "Room between what is in a section",
        px(page::SECTION_SPACING),
    );
}

fn form(cited: &mut Cited) {
    use crate::layout::form;
    cited.value(
        "control-width",
        "How wide a slider or a field is at its row's end",
        px(form::CONTROL_WIDTH),
    );
    cited.value(
        "stacked-gap",
        "Room between a row's title and a control under it",
        px(form::STACKED_GAP),
    );
}

fn scrollbar(cited: &mut Cited) {
    cited.value(
        "scrollbar",
        "How thick a scrollbar is, and under the pointer",
        format!(
            "{} and {}",
            px(crate::tree::BAR_SLIM),
            px(crate::tree::BAR_WIDE)
        ),
    );
    cited.value(
        "scrollbar-thumb",
        "How long a scrollbar's thumb is",
        format!(
            "{} to {}",
            px(crate::tree::BAR_SHORTEST),
            px(crate::tree::BAR_LONGEST)
        ),
    );
}

fn sidebar(cited: &mut Cited) {
    use crate::{app_window as window, preferences as page};
    cited.table(
        "sidebar",
        &["Part", "Size"],
        &[
            vec!["A page's row, tall".to_owned(), px(page::SIDEBAR_ITEM)],
            vec!["Its corners".to_owned(), px(page::SIDEBAR_ITEM_RADIUS)],
            vec!["Between rows".to_owned(), px(page::SIDEBAR_SPACING)],
            vec![
                "From the panel's sides to a row".to_owned(),
                px(page::SIDEBAR_SIDES),
            ],
            vec![
                "Inside a row's ends".to_owned(),
                px(page::SIDEBAR_ITEM_SIDES),
            ],
            vec!["A row's icon".to_owned(), px(page::SIDEBAR_ICON)],
            vec![
                "From the icon to the name".to_owned(),
                px(page::SIDEBAR_ICON_SPACING),
            ],
            vec![
                "A section's title, tall".to_owned(),
                px(page::SIDEBAR_TITLE),
            ],
            vec!["Between sections".to_owned(), px(page::SIDEBAR_SECTIONS)],
        ],
    );
    cited.value(
        "panel-row-sides",
        "Room at the ends of the side panel's top row",
        px(window::PANEL_SIDES),
    );
    cited.value(
        "sidebar-slide",
        "The spring the sidebars slide and fade on",
        spring_named(window::SLIDE),
    );
    cited.value(
        "sidebar-shrink-deadband",
        "Width drop needed before a content-fitted sidebar springs back on item removal",
        px(crate::tree::SIDEBAR_SHRINK_DEADBAND),
    );
}

fn roundness(cited: &mut Cited) {
    use crate::{button, controls as control, dialog, menu, navigation, preferences as page, rows};
    use meridian_style::WINDOW_RADIUS;
    let rows = [
        ("A window", WINDOW_RADIUS),
        ("A dialog", dialog::SHEET_RADIUS),
        ("An alert", dialog::ALERT_RADIUS),
        ("A sheet along a window's bottom", dialog::BOTTOM_RADIUS),
        ("A card list", control::LIST_RADIUS),
        ("A large button", button::LARGE_RADIUS),
        ("A regular button", button::REGULAR_RADIUS),
        ("A small button", button::SMALL_RADIUS),
        ("A toggle group", rows::TOGGLE_RADIUS),
        (
            "A toggle in it",
            rows::TOGGLE_RADIUS - rows::TOGGLE_PADDING / meridian_style::CONTINUOUS,
        ),
        ("A spin button", rows::SPIN_BUTTON_RADIUS),
        ("A page's row in the sidebar", page::SIDEBAR_ITEM_RADIUS),
        ("A card of choices", menu::RADIUS),
        (
            "A choice on it",
            menu::RADIUS - rows::MENU_PADDING / meridian_style::CONTINUOUS,
        ),
        ("A menu", menu::RADIUS),
        (
            "A capsule, or a pill on the toolbar",
            navigation::CAPSULE_RADIUS,
        ),
    ];
    let rows: Vec<Vec<String>> = rows
        .into_iter()
        .map(|(part, radius)| vec![part.to_owned(), px(radius)])
        .collect();
    cited.table("radii", &["Part", "Corners"], &rows);
    cited.value(
        "corner-span",
        "How far along each side a corner bends, of its radius",
        format!("{} times", corner_span()),
    );
}

fn corner_span() -> String {
    const COVERAGE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../meridian-renderer/src/shaders/coverage.glsl"
    );
    let shader = fs::read_to_string(COVERAGE).expect("the renderer's coverage shader");
    shader
        .lines()
        .find_map(|line| line.strip_prefix("const float CONTINUOUS = "))
        .and_then(|value| value.strip_suffix(';'))
        .expect("the shader names how far a corner bends")
        .to_owned()
}

fn switches_and_sliders(cited: &mut Cited) {
    use crate::controls as control;
    cited.value(
        "switch",
        "A switch's track",
        format!("{} × {}", px(control::SWITCH.0), px(control::SWITCH.1)),
    );
    cited.value(
        "switch-knob-off",
        "A switch's knob while it is off",
        px(control::SWITCH_KNOB_OFF),
    );
    cited.value(
        "switch-knob-on",
        "A switch's knob while it is on",
        px(control::SWITCH_KNOB_ON),
    );
    cited.value(
        "switch-ring",
        "The ring round a switch that is off",
        px(control::SWITCH_RING),
    );
    cited.value("check", "A check box or a radio", px(control::RADIO));
    cited.value(
        "check-ring",
        "The ring of one not chosen",
        px(control::RING),
    );
    cited.value("slider", "How tall a slider is", px(control::SLIDER));
    cited.value(
        "slider-track",
        "How thick a slider's track is",
        px(control::SLIDER_TRACK),
    );
    cited.value("slider-knob", "A slider's knob", px(control::SLIDER_KNOB));
    cited.value(
        "level-slider-radius",
        "How round a level slider is",
        px(control::LEVEL_RADIUS),
    );
}

fn controls(cited: &mut Cited) {
    use crate::{button, controls as control, rows};
    cited.table(
        "buttons",
        &["Button", "Height", "Corners"],
        &[
            vec![
                "Small".to_owned(),
                px(button::SMALL),
                px(button::SMALL_RADIUS),
            ],
            vec![
                "Regular".to_owned(),
                px(button::REGULAR),
                px(button::REGULAR_RADIUS),
            ],
            vec![
                "Large".to_owned(),
                px(button::LARGE),
                px(button::LARGE_RADIUS),
            ],
        ],
    );
    cited.value(
        "button-sides",
        "Room beside a button's words",
        px(button::SIDES),
    );
    cited.value("button-symbol", "A button's symbol", px(button::SYMBOL));
    cited.value("row", "How tall a row is at least", px(rows::ROW));
    cited.value("row-sides", "Room at a row's sides", px(rows::ROW_SIDES));
    cited.value(
        "row-spacing",
        "Room between what is side by side in a row",
        px(rows::ROW_SPACING),
    );
    cited.value(
        "list-radius",
        "How round a card list's corners are",
        px(control::LIST_RADIUS),
    );
    switches_and_sliders(cited);
    cited.value(
        "slider-held",
        "How much larger a slider's knob grows while held",
        format!("{}×", number(control::HELD_KNOB)),
    );
    cited.value(
        "progress",
        "How tall a progress bar is",
        px(control::PROGRESS),
    );
    cited.value("level", "How tall a level is", px(control::LEVEL));
    cited.value("tooltip", "How tall a tooltip is", px(control::TOOLTIP));
    cited.value(
        "tooltip-wait",
        "How long the pointer rests before a tooltip shows",
        format!("{} ms", crate::input::TOOLTIP_WAIT.as_millis()),
    );
    cited.value(
        "toggle",
        "How tall and wide a toggle of a toggle group is at least",
        px(rows::TOGGLE),
    );
    cited.value(
        "toggle-room",
        "Room inside a toggle group round its toggles",
        px(rows::TOGGLE_PADDING),
    );
    cited.value(
        "toggle-radius",
        "How round a toggle group is",
        px(rows::TOGGLE_RADIUS),
    );
    cited.value(
        "window-button",
        "A window's own button",
        px(crate::window_buttons::CIRCLE),
    );
    cited.value(
        "window-button-spacing",
        "Room between a window's own buttons",
        px(crate::window_buttons::SPACING),
    );
}

fn pill(cited: &mut Cited) {
    use crate::navigation;
    cited.value(
        "pill",
        "How tall the pill of actions on what is chosen is",
        px(navigation::PILL),
    );
    cited.value(
        "pill-bottom",
        "How far the pill of actions is from a window's bottom",
        px(navigation::PILL_BOTTOM),
    );
    cited.value(
        "pill-sides",
        "How far the pill of actions keeps from a window's sides",
        px(navigation::PILL_SIDES),
    );
    cited.value(
        "pill-most",
        "How wide the pill of actions grows at most",
        px(navigation::PILL_MOST),
    );
    cited.value(
        "pill-room",
        "How far the pill's actions are inside its ends",
        px(navigation::PILL_ROOM),
    );
    cited.value(
        "pill-symbol",
        "An action's symbol on the pill",
        px(navigation::PILL_SYMBOL),
    );
}

fn containers(cited: &mut Cited) {
    use crate::{dialog, navigation, preferences};
    cited.value(
        "sheet-radius",
        "How round a dialog is",
        px(dialog::SHEET_RADIUS),
    );
    cited.value(
        "dialog-header",
        "How tall a dialog's header is",
        px(dialog::DIALOG_HEADER),
    );
    cited.value(
        "preferences-width",
        "How wide a dialog of settings is",
        px(preferences::SETTINGS_DIALOG_WIDTH),
    );
    cited.value(
        "alert-radius",
        "How round an alert is",
        px(dialog::ALERT_RADIUS),
    );
    cited.value(
        "alert-width",
        "How wide an alert is",
        px(dialog::ALERT_WIDTH),
    );
    cited.value(
        "dialog-room",
        "The room a dialog keeps on each side before it lies along the bottom",
        px(dialog::DIALOG_ROOM),
    );
    cited.value(
        "bottom-inset",
        "How far a sheet along the bottom keeps from the window's edges",
        px(dialog::BOTTOM_INSET),
    );
    cited.value(
        "bottom-radius",
        "How round a sheet along the bottom is",
        px(dialog::BOTTOM_RADIUS),
    );
    cited.value(
        "bottom-answer",
        "How tall an alert's answer along the bottom is",
        px(dialog::BOTTOM_ANSWER),
    );
    cited.value("toast", "How tall a toast is", px(dialog::TOAST));
    cited.value(
        "toast-bottom",
        "How far a toast is from the window's bottom",
        px(dialog::TOAST_BOTTOM),
    );
    cited.value(
        "banner",
        "How tall a banner of one line is",
        px(dialog::BANNER_HEIGHT),
    );
    menus(cited);
    cited.value(
        "empty-state-icon",
        "An empty state's icon",
        px(navigation::EMPTY_STATE_ICON),
    );
    cited.value(
        "tab-widths",
        "How wide a tab is, from its least to its most",
        format!(
            "{} to {}",
            px(crate::tabs::TAB_LEAST),
            px(crate::tabs::TAB_MOST)
        ),
    );
    cited.value(
        "empty-state-width",
        "How wide an empty state's words run at most",
        px(navigation::EMPTY_STATE_WIDTH),
    );
}

fn menus(cited: &mut Cited) {
    use crate::menu;
    cited.value("menu-radius", "How round a menu is", px(menu::RADIUS));
    cited.value("menu-item", "How tall a menu's item is", px(menu::ITEM));
    cited.value(
        "menu-room",
        "Room inside a menu round its items",
        px(menu::PADDING),
    );
    cited.value(
        "menu-most",
        "How wide a menu grows at most",
        px(menu::MAX_WIDTH),
    );
    cited.value(
        "popover-radius",
        "How round the card of a combo row's or a button's choices is",
        px(menu::RADIUS),
    );
    cited.value(
        "popover-item",
        "How tall a choice on that card is",
        px(menu::ITEM),
    );
    cited.value(
        "popover-least",
        "How wide that card is at least",
        px(crate::rows::MENU_WIDTH),
    );
}

fn room(cited: &mut Cited) {
    use crate::{controls, dialog, menu, navigation, rows, table};
    cited.value(
        "tooltip-sides",
        "How far a tooltip's words are inside its ends",
        px(controls::TOOLTIP_SIDES),
    );
    cited.value(
        "spin-field",
        "How wide a spin row's field is",
        px(rows::SPIN_FIELD),
    );
    cited.value(
        "spin-button",
        "A spin row's round buttons",
        px(rows::SPIN_BUTTON),
    );
    cited.value(
        "spin-spacing",
        "Room between a spin row's field and buttons",
        px(rows::SPIN_SPACING),
    );
    cited.value(
        "alert-sides",
        "How far an alert's words are from its sides",
        px(dialog::ALERT_SIDES),
    );
    cited.value(
        "alert-top",
        "How far an alert's heading is from its top",
        px(dialog::ALERT_TOP),
    );
    cited.value(
        "answer-spacing",
        "Room between an alert's answers",
        px(dialog::ANSWER_SPACING),
    );
    cited.value(
        "bottom-answer-spacing",
        "Room between an alert's answers along the bottom",
        px(dialog::BOTTOM_ANSWER_SPACING),
    );
    cited.value(
        "toast-sides",
        "How far a toast keeps from the window's sides",
        px(dialog::TOAST_SIDES),
    );
    cited.value(
        "menu-item-sides",
        "How far a menu item's label is inside its ends",
        px(menu::ITEM_SIDES),
    );
    cited.value(
        "popover-room",
        "Room inside that card round its choices",
        px(rows::MENU_PADDING),
    );
    cited.value(
        "popover-item-sides",
        "How far a choice's words are inside its ends",
        px(rows::MENU_ROW_SIDES),
    );
    cited.value(
        "empty-state-spacing",
        "Room between an empty state's icon, title and words",
        px(navigation::EMPTY_STATE_SPACING),
    );
    cited.value(
        "tabs-spacing",
        "Room between the capsules of a tab bar",
        px(crate::tabs::TABS_SPACING),
    );
    cited.value(
        "index-width",
        "How wide an index's marks are",
        px(navigation::INDEX_WIDTH),
    );
    cited.value(
        "table-row",
        "How tall a table's rows and its titles are",
        px(table::ROW),
    );
    cited.value(
        "table-cell-sides",
        "Room at the sides of a table's cells",
        px(table::CELL_SIDES),
    );
}
