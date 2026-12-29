//! How the panel looks and tells the time, and the applets on it, which
//! meridian-shell reads.

use meridian_applets::Lane;
use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{Sender, View, Widget, section, sections};

use crate::{
    applet_sources::Sources,
    applets::{Applets, Owner},
    config,
    edge_style::{EdgeStyle, PanelSettings},
    rows::{group, nav_row, subpage_row},
    window::{Message as Shown, Page, SubpageView, Ui},
};

const SUBPAGE_CLOCK: &str = "clock";
const SUBPAGE_APPLETS: &str = "applets";

struct Panel {
    applets: Applets,
    sources: Sources,
    style: EdgeStyle,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    Box::new(Panel {
        sources: Sources::new(sender),
        applets: Applets::new(Owner::Panel, sender),
        style: EdgeStyle::new(Box::new(PanelSettings), "panel-color", Shown::Panel, sender),
    })
}

impl Panel {
    fn bar_section(&self, ui: &Ui) -> View<Shown> {
        let (heights, widths) = (groups::Panel::HEIGHTS, groups::Panel::WIDTHS);
        let shown = self.style.shown();
        let mut rows = self.style.rows();
        rows.push(config::live_scale::<groups::Panel, _>(
            ui,
            |panel| &mut panel.height,
            "height",
            tr!("height"),
            "",
            (f64::from(*heights.start()), f64::from(*heights.end())),
        ));
        if ["floating", "floating-bar", "attached"].contains(&shown.as_str()) {
            rows.push(config::live_scale::<groups::Panel, _>(
                ui,
                |panel| &mut panel.width,
                "width",
                tr!("width"),
                "",
                (f64::from(*widths.start()), f64::from(*widths.end())),
            ));
        }
        group(tr!("panel"), "", rows).key("bar")
    }

    fn subpages_section() -> View<Shown> {
        let panel = config::get::<groups::Panel>();
        let applet_count = panel.layouts.get("").map_or(0, Vec::len);
        section("")
            .rows([
                subpage_row(
                    tr!("clock"),
                    clock_subtitle(&panel),
                    SUBPAGE_CLOCK,
                    "clock-link",
                ),
                subpage_row(
                    tr!("applets"),
                    tr!("applets-count", count = applet_count),
                    SUBPAGE_APPLETS,
                    "applets-link",
                ),
            ])
            .key("panel-subpages")
            .into()
    }

    fn clock_section() -> View<Shown> {
        let clock = [
            config::switch::<groups::Panel>(
                |panel| &mut panel.clock_date,
                "clock-show-date",
                tr!("show-the-date"),
                "",
            ),
            config::switch::<groups::Panel>(
                |panel| &mut panel.clock_weekday,
                "clock-show-weekday",
                tr!("show-the-weekday"),
                "",
            ),
            config::switch::<groups::Panel>(
                |panel| &mut panel.clock_seconds,
                "clock-show-seconds",
                tr!("show-seconds"),
                "",
            ),
            nav_row(
                tr!("date-time"),
                tr!("date-time-clock-subtitle"),
                Shown::Found("date-time", None, Some("clock")),
                "date-time-link",
            ),
        ];
        group(tr!("clock"), "", clock).key("clock")
    }

    fn applets_subpage(&self, ui: &Ui) -> View<Shown> {
        let mut groups = vec![
            section(tr!("applets"))
                .description(tr!("drag-one-to-move-it-within"))
                .suffix(self.applets.reset_button())
                .key("applets")
                .into(),
        ];
        groups.extend(self.applets.display_group(ui));
        let mut lanes = Vec::new();
        let titles = [tr!("left"), tr!("center"), tr!("right")];
        for ((lane, card), title) in Lane::ALL
            .into_iter()
            .zip(self.applets.lane_cards(ui))
            .zip(titles)
        {
            let lane_group = section(title)
                .suffix(self.applets.add_button(Some(lane)))
                .content(card);
            lanes.push(View::from(lane_group).key(("lane", lane.index())));
        }
        groups.push(Applets::area(lanes));
        groups.push(self.sources.group(ui));
        groups.extend(self.applets.approved_group());
        sections(groups).into()
    }
}

fn clock_subtitle(panel: &groups::Panel) -> String {
    let mut parts = Vec::new();
    if panel.clock_date {
        parts.push(tr!("show-the-date"));
    }
    if panel.clock_weekday {
        parts.push(tr!("show-the-weekday"));
    }
    if panel.clock_seconds {
        parts.push(tr!("show-seconds"));
    }
    if parts.is_empty() {
        tr!("clock-time-only")
    } else {
        parts.join(" · ")
    }
}

impl Page for Panel {
    fn showing(&mut self, shown: bool) {
        self.applets.showing(shown);
    }

    fn update(&mut self, ui: &Ui, message: &Shown) {
        self.applets.update(ui, message);
        self.sources.update(ui, message);
        match message {
            Shown::Panel(message) => self.style.update(message),
            Shown::Escape if self.style.choosing_color() => {
                self.style.update(&crate::edge_style::Message::Close);
            }
            _ => {}
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        sections([self.bar_section(ui), Self::subpages_section()]).into()
    }

    fn subpage(&self, ui: &Ui, id: &str) -> Option<SubpageView> {
        match id {
            SUBPAGE_CLOCK => Some(SubpageView::new(
                tr!("clock"),
                sections([Self::clock_section()]),
            )),
            SUBPAGE_APPLETS => Some(SubpageView::new(tr!("applets"), self.applets_subpage(ui))),
            _ => None,
        }
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        self.style.dialog(ui).or_else(|| self.applets.dialog(ui))
    }

    fn lifted(&self) -> Option<View<Shown>> {
        self.applets.lifted()
    }
}
