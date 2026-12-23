//! Workspaces, the overview, and window tiling.

use std::rc::Rc;

use meridian_config::groups::{self, Workspaces};
use meridian_locale::tr;
use meridian_toolkit::{
    Steps, View, Widget, WidgetInput, card_list, expander_row, section, sections, spin_row,
};

use crate::{
    config,
    rows::group,
    window::{Message as Shown, Page, Ui},
};

#[derive(Debug, Clone)]
pub enum Message {
    Count(f64),
}

struct Multitasking;

pub fn page(_: &meridian_toolkit::Sender<Shown>) -> Box<dyn Page> {
    Box::new(Multitasking)
}

impl Page for Multitasking {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let Shown::Multitasking(message) = message else {
            return;
        };
        match *message {
            Message::Count(count) => {
                config::change::<Workspaces>(move |workspaces| {
                    workspaces.count = count.round() as u32;
                });
            }
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let mut groups = vec![workspaces_section(), overview_section()];
        groups.extend(touch_gestures_section(ui));
        groups.push(tiling_section(ui));
        sections(groups).into()
    }
}

fn workspaces_section() -> View<Shown> {
    let workspaces = config::get::<Workspaces>();
    let dynamic = workspaces.dynamic;
    let count_locked = config::locked::<Workspaces>("count", |workspaces| {
        workspaces.count = workspaces.count.wrapping_add(1);
    });
    let rows = [
        config::switch::<Workspaces>(
            |workspaces| &mut workspaces.dynamic,
            "dynamic",
            tr!("dynamic-workspaces"),
            tr!("one-empty-workspace-is-always-kept"),
        ),
        spin_row(
            tr!("number-of-workspaces"),
            f64::from(workspaces.count),
            Steps::new(
                f64::from(*Workspaces::COUNTS.start()),
                f64::from(*Workspaces::COUNTS.end()),
                1.0,
            ),
            |count| Shown::Multitasking(Message::Count(count)),
        )
        .subtitle(config::subtitle_of(count_locked, ""))
        .enabled(!dynamic && !count_locked)
        .key("count")
        .into(),
    ];
    section(tr!("workspaces"))
        .contents(Some(card_list(rows)))
        .key("workspaces")
        .into()
}

fn windows_switch(
    field: fn(&mut groups::Windows) -> &mut bool,
    key: &'static str,
    title: String,
    subtitle: String,
) -> View<Shown> {
    config::switch::<groups::Windows>(field, key, title, subtitle)
}

fn overview_section() -> View<Shown> {
    group(
        tr!("overview"),
        "",
        [
            windows_switch(
                |windows| &mut windows.hot_corner,
                "hot-corner",
                tr!("hot-corner"),
                tr!("hot-corner-subtitle"),
            ),
            windows_switch(
                |windows| &mut windows.overview_hides_top_bar,
                "overview-hides-top-bar",
                tr!("hide-panel"),
                tr!("while-the-overview-is-open"),
            ),
            windows_switch(
                |windows| &mut windows.overview_hides_dock,
                "overview-hides-dock",
                tr!("hide-dock"),
                tr!("while-the-overview-is-open"),
            ),
        ],
    )
    .key("overview")
}

fn show_touch_gestures(touchscreen: bool, handheld: bool, enabled: bool) -> bool {
    touchscreen || handheld || enabled
}

fn touch_gestures_section(ui: &Ui) -> Option<View<Shown>> {
    let touchscreen = ui
        .display()
        .is_some_and(meridian_toolkit::Display::touchscreen);
    let handheld = meridian_device::current().handheld();
    let enabled = config::get::<groups::DeviceSettings>().bottom_edge_gestures;
    if !show_touch_gestures(touchscreen, handheld, enabled) {
        return None;
    }
    Some(
        group(
            tr!("touch-gestures"),
            "",
            [config::switch::<groups::DeviceSettings>(
                |device| &mut device.bottom_edge_gestures,
                "bottom-edge-gestures",
                tr!("one-finger-from-the-bottom"),
                tr!("one-finger-from-the-bottom-subtitle"),
            )],
        )
        .key("touch-gestures"),
    )
}

fn tiling_section(ui: &Ui) -> View<Shown> {
    group(
        tr!("window-tiling"),
        "",
        [
            windows_switch(
                |windows| &mut windows.edge_tiling,
                "edge-tiling",
                tr!("tile-at-screen-edges"),
                tr!("tile-at-screen-edges-subtitle"),
            ),
            gaps_row(ui),
            windows_switch(
                |windows| &mut windows.snap_layouts,
                "snap-layouts",
                tr!("snap-layouts"),
                tr!("snap-layouts-subtitle"),
            ),
        ],
    )
    .key("tiling")
}

fn gaps_row(ui: &Ui) -> View<Shown> {
    const GAPS: &str = "window-gaps";
    let on = config::get::<groups::Windows>().window_gaps;
    let expanded = ui.is_expanded(GAPS);
    let enable = if on {
        config::changing::<groups::Windows>(|windows| windows.window_gaps = false)
    } else {
        Shown::Both(Rc::from([
            config::changing::<groups::Windows>(|windows| windows.window_gaps = true),
            Shown::Expand(GAPS.to_owned(), true),
        ]))
    };
    let (least, most) = groups::Windows::GAPS.into_inner();
    let steps = Steps::new(f64::from(least), f64::from(most), 1.0);
    let room =
        |field, key, title: String| config::spin::<groups::Windows>(field, key, title, "", steps);
    expander_row(
        tr!("window-gaps"),
        [
            room(
                |windows| &mut windows.tile_gap_inner,
                "tile-gap-inner",
                tr!("room-between-windows"),
            ),
            room(
                |windows| &mut windows.tile_gap_outer,
                "tile-gap-outer",
                tr!("room-around-windows"),
            ),
        ],
    )
    .on_expand(expanded, Shown::Expand(GAPS.to_owned(), !expanded))
    .enable_switch(on, enable)
    .key(GAPS)
    .into()
}

#[cfg(test)]
mod tests;
