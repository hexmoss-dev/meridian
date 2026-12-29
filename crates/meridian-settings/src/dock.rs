//! When the dock shows, how large its icons are and which applets it has,
//! which meridian-shell reads.

use meridian_applets::Lane;
use meridian_config::groups::{self, DockEdge, DockVisibility};
use meridian_locale::{tr, tr_noop};
use meridian_toolkit::{Sender, View, Widget, WidgetInput, files, list_row, section, sections};

use crate::{
    applets::{Applets, Owner},
    config,
    edge_style::{self, DockSettings, EdgeStyle},
    rows::{group, row_button, subpage_row},
    window::{Message as Shown, Page, SubpageView, Ui},
};

const SUBPAGE_LAYOUT: &str = "layout";
const SUBPAGE_APPLETS: &str = "applets";
const SUBPAGE_FOLDERS: &str = "folders";

const HIDING: [(DockVisibility, &str, &str); 3] = [
    (
        DockVisibility::Always,
        tr_noop!("off"),
        tr_noop!("the-dock-is-always-shown"),
    ),
    (
        DockVisibility::Dodge,
        tr_noop!("smart"),
        tr_noop!("the-dock-hides-while-the-window"),
    ),
    (
        DockVisibility::Autohide,
        tr_noop!("always"),
        tr_noop!("the-dock-shows-when-the-pointer"),
    ),
];

struct Dock {
    sender: Sender<Shown>,
    applets: Applets,
    style: EdgeStyle,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    Box::new(Dock {
        sender: sender.clone(),
        applets: Applets::new(Owner::Dock, sender),
        style: EdgeStyle::new(Box::new(DockSettings), "dock-color", Shown::Dock, sender),
    })
}

impl Dock {
    fn choose_folder(&self) -> Shown {
        let sender = self.sender.clone();
        Shown::Choose(std::rc::Rc::new(move || {
            let sender = sender.clone();
            meridian_loop::spawn(async move {
                let chosen =
                    files::open(files::Asked::new(tr!("choose-a-folder")).folder(true)).await;
                let Some(path) = chosen.ok().and_then(|paths| paths.into_iter().next()) else {
                    return;
                };
                let uri = meridian_desktop::exec::uri_of_path(&path);
                config::change::<groups::Dock>(|dock| {
                    if !dock.folders.contains(&uri) {
                        dock.folders.push(uri);
                    }
                });
                sender.send(Shown::Refresh);
            });
        }))
    }

    fn dock_section(&self, ui: &Ui, dock: &groups::Dock) -> View<Shown> {
        let meaning = HIDING
            .iter()
            .find(|(value, _, _)| *value == dock.visibility)
            .map(|(_, _, meaning)| tr!(*meaning))
            .unwrap_or_default();
        let scales = groups::Dock::MAGNIFICATION_SCALES;
        let magnification_size = config::live_scale::<groups::Dock, _>(
            ui,
            |dock| &mut dock.magnification_scale,
            "magnification-scale",
            tr!("magnification-size"),
            "",
            (*scales.start(), *scales.end()),
        )
        .enabled(dock.magnification);
        let sizes = groups::Dock::ICON_SIZES;
        let mut rows = self.style.rows();
        rows.extend(vec![
            config::choices::<groups::Dock, _>(
                |dock| &mut dock.visibility,
                "visibility",
                tr!("auto-hide"),
                meaning,
                HIDING
                    .iter()
                    .map(|&(value, label, _)| (value, tr!(label)))
                    .collect(),
            ),
            config::live_scale::<groups::Dock, _>(
                ui,
                |dock| &mut dock.icon_size,
                "icon-size",
                tr!("icon-size"),
                "",
                (f64::from(*sizes.start()), f64::from(*sizes.end())),
            ),
            config::switch::<groups::Dock>(
                |dock| &mut dock.magnification,
                "magnification",
                tr!("magnification"),
                tr!("icons-grow-as-the-pointer-passes"),
            ),
            magnification_size,
            config::switch::<groups::Dock>(
                |dock| &mut dock.current_workspace_only,
                "current-workspace-only",
                tr!("only-apps-on-the-workspace-shown"),
                tr!("pinned-apps-stay"),
            ),
            config::switch::<groups::Dock>(
                |dock| &mut dock.live_previews,
                "live-previews",
                tr!("live-previews"),
                tr!("minimized-windows-keep-drawing-in-the"),
            ),
        ]);
        group(tr!("dock"), tr!("apps-are-pinned-and-unpinned-from"), rows).key("dock")
    }

    fn subpages_section(dock: &groups::Dock) -> View<Shown> {
        let mut rows = vec![
            subpage_row(
                tr!("layout"),
                edge_label(dock.edge_landscape),
                SUBPAGE_LAYOUT,
                "dock-layout-link",
            ),
            subpage_row(
                tr!("applets"),
                tr!("applets-count", count = dock.applets.len()),
                SUBPAGE_APPLETS,
                "dock-applets-link",
            ),
        ];
        if meridian_applets::dock_applets(dock)
            .iter()
            .any(|applet| applet == "folders")
        {
            let folder_count = dock.folders.len() + usize::from(dock.show_downloads);
            rows.push(subpage_row(
                tr!("folders"),
                tr!("folders-count", count = folder_count),
                SUBPAGE_FOLDERS,
                "dock-folders-link",
            ));
        }
        section("").rows(rows).key("dock-subpages").into()
    }

    fn layout_section(&self) -> View<Shown> {
        let edges = || {
            vec![
                (DockEdge::Bottom, tr!("bottom")),
                (DockEdge::Left, tr!("left")),
                (DockEdge::Right, tr!("right")),
            ]
        };
        let mut rows = vec![
            config::choices::<groups::Dock, _>(
                |dock| &mut dock.edge_landscape,
                "edge-landscape",
                tr!("position-in-landscape"),
                "",
                edges(),
            ),
            config::choices::<groups::Dock, _>(
                |dock| &mut dock.edge_portrait,
                "edge-portrait",
                tr!("position-in-portrait"),
                "",
                edges(),
            ),
        ];
        if !["scheme", "solid"].contains(&self.style.shown().as_str()) {
            rows.push(config::switch::<groups::Dock>(
                |dock| &mut dock.whole_edge,
                "whole-edge",
                tr!("along-the-whole-edge"),
                tr!("applets-at-the-start-and-the"),
            ));
        }
        group(tr!("layout"), "", rows).key("layout")
    }

    fn applets_area(&self, ui: &Ui) -> View<Shown> {
        let titles = [tr!("start"), tr!("center"), tr!("end")];
        let lanes = Lane::ALL
            .into_iter()
            .zip(self.applets.lane_cards(ui))
            .zip(titles)
            .map(|((lane, card), title)| {
                let lane_group = section(title)
                    .suffix(self.applets.add_button(Some(lane)))
                    .content(card);
                View::from(lane_group).key(("lane", lane.index()))
            })
            .collect();
        Applets::area(lanes)
    }

    fn applets_subpage(&self, ui: &Ui) -> View<Shown> {
        sections([
            section(tr!("applets"))
                .description(tr!("everything-on-the-dock-in-order"))
                .suffix(self.applets.reset_button())
                .key("applets")
                .into(),
            self.applets_area(ui),
        ])
        .into()
    }

    fn folders_section(&self, dock: &groups::Dock) -> View<Shown> {
        let mut rows = vec![config::switch::<groups::Dock>(
            |dock| &mut dock.show_downloads,
            "show-downloads",
            tr!("downloads"),
            "",
        )];
        for uri in &dock.folders {
            let folder = meridian_desktop::exec::path_of_uri(uri);
            let gone = uri.clone();
            rows.push(
                list_row(
                    folder
                        .as_deref()
                        .and_then(std::path::Path::file_name)
                        .map(|name| name.display().to_string())
                        .unwrap_or_default(),
                )
                .subtitle(folder.map_or_else(|| uri.clone(), |path| path.display().to_string()))
                .suffix(row_button(
                    "list-remove-symbolic",
                    &tr!("remove"),
                    config::changing::<groups::Dock>(move |dock| {
                        dock.folders.retain(|kept| *kept != gone);
                    }),
                ))
                .key(uri.clone())
                .into(),
            );
        }
        section(tr!("folders"))
            .description(tr!("folders-dropped-on-the-dock-are"))
            .suffix(
                row_button(
                    "list-add-symbolic",
                    &tr!("add-folder-2"),
                    self.choose_folder(),
                )
                .key("add-folder"),
            )
            .rows(rows)
            .key("folders")
            .into()
    }
}

fn edge_label(edge: DockEdge) -> String {
    match edge {
        DockEdge::Bottom => tr!("bottom"),
        DockEdge::Left => tr!("left"),
        DockEdge::Right => tr!("right"),
    }
}

impl Page for Dock {
    fn showing(&mut self, shown: bool) {
        self.applets.showing(shown);
    }

    fn update(&mut self, ui: &Ui, message: &Shown) {
        self.applets.update(ui, message);
        match message {
            Shown::Dock(message) => self.style.update(message),
            Shown::Escape if self.style.choosing_color() => {
                self.style.update(&edge_style::Message::Close);
            }
            _ => {}
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let dock = config::get::<groups::Dock>();
        sections([self.dock_section(ui, &dock), Self::subpages_section(&dock)]).into()
    }

    fn subpage(&self, ui: &Ui, id: &str) -> Option<SubpageView> {
        match id {
            SUBPAGE_LAYOUT => Some(SubpageView::new(
                tr!("layout"),
                sections([self.layout_section()]),
            )),
            SUBPAGE_APPLETS => Some(SubpageView::new(tr!("applets"), self.applets_subpage(ui))),
            SUBPAGE_FOLDERS => {
                let dock = config::get::<groups::Dock>();
                Some(SubpageView::new(
                    tr!("folders"),
                    sections([self.folders_section(&dock)]),
                ))
            }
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
