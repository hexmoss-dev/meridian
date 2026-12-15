//! Workspaces, as many as are used or a number of them.

use meridian_config::groups::Workspaces;
use meridian_locale::tr;
use meridian_toolkit::{
    Steps, View, Widget, WidgetInput, WidgetLook, card_list, section, sections, spin_row,
    style::DISABLED,
};

use crate::{
    config,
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

    fn view(&self, _: &Ui) -> View<Shown> {
        let workspaces = config::get::<Workspaces>();
        let dynamic = workspaces.dynamic;
        let count_locked = config::locked::<Workspaces>(|workspaces| {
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
            .opacity(if dynamic { DISABLED } else { 1.0 })
            .key("count")
            .into(),
        ];
        sections([section(tr!("workspaces"))
            .contents(Some(card_list(rows)))
            .key("workspaces")])
        .into()
    }
}
