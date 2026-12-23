//! What an app tells of itself: its about dialog.

use meridian_motion::Spring;
use meridian_text::Font;

use crate::{
    WidgetInput, WidgetLayout, WidgetLook,
    access::Role,
    button::icon_button,
    controls::{BadgeKind, badge, card_list},
    dialog::{DIALOG_HEADER, SHEET_RADIUS, modal_sheet, wrap_scrim},
    i18n::tr,
    rows::list_row,
    style::DIM,
    view::{
        Align, Axis, Insets, Key, Keysym, Kind, Sink, View, Widget, icon, label, owned_tabs_stack,
        scroll, themed_icon,
    },
};

const ABOUT_WIDTH: f32 = 400.0;
const APP_ICON: f32 = 96.0;
const LINK_ICON: f32 = 16.0;
const HEADER_TITLE_SIDES: f32 = 48.0;
/// How tall the dialog grows before its content scrolls.
const DIALOG_MOST: f32 = 560.0;
const ABOUT_MAIN_PAGE: &str = "main";
const ABOUT_LEGAL_PAGE: &str = "legal";

struct SpdxLicense {
    id: &'static str,
    title: &'static str,
    url: &'static str,
}

const SPDX_LICENSES: &[SpdxLicense] = &[
    SpdxLicense {
        id: "GPL-3.0-or-later",
        title: "GNU General Public License 3.0 or later",
        url: "https://www.gnu.org/licenses/gpl-3.0.html",
    },
    SpdxLicense {
        id: "GPL-3.0-only",
        title: "GNU General Public License 3.0",
        url: "https://www.gnu.org/licenses/gpl-3.0.html",
    },
    SpdxLicense {
        id: "GPL-2.0-or-later",
        title: "GNU General Public License 2.0 or later",
        url: "https://www.gnu.org/licenses/old-licenses/gpl-2.0.html",
    },
    SpdxLicense {
        id: "GPL-2.0-only",
        title: "GNU General Public License 2.0",
        url: "https://www.gnu.org/licenses/old-licenses/gpl-2.0.html",
    },
    SpdxLicense {
        id: "LGPL-3.0-or-later",
        title: "GNU Lesser General Public License 3.0 or later",
        url: "https://www.gnu.org/licenses/lgpl-3.0.html",
    },
    SpdxLicense {
        id: "LGPL-3.0-only",
        title: "GNU Lesser General Public License 3.0",
        url: "https://www.gnu.org/licenses/lgpl-3.0.html",
    },
    SpdxLicense {
        id: "LGPL-2.1-or-later",
        title: "GNU Lesser General Public License 2.1 or later",
        url: "https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html",
    },
    SpdxLicense {
        id: "LGPL-2.1-only",
        title: "GNU Lesser General Public License 2.1",
        url: "https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html",
    },
    SpdxLicense {
        id: "AGPL-3.0-or-later",
        title: "GNU Affero General Public License 3.0 or later",
        url: "https://www.gnu.org/licenses/agpl-3.0.html",
    },
    SpdxLicense {
        id: "AGPL-3.0-only",
        title: "GNU Affero General Public License 3.0",
        url: "https://www.gnu.org/licenses/agpl-3.0.html",
    },
    SpdxLicense {
        id: "MIT",
        title: "MIT License",
        url: "https://opensource.org/license/mit",
    },
    SpdxLicense {
        id: "Apache-2.0",
        title: "Apache License 2.0",
        url: "https://www.apache.org/licenses/LICENSE-2.0",
    },
    SpdxLicense {
        id: "MPL-2.0",
        title: "Mozilla Public License 2.0",
        url: "https://www.mozilla.org/en-US/MPL/2.0/",
    },
    SpdxLicense {
        id: "BSD-3-Clause",
        title: "BSD 3-Clause License",
        url: "https://opensource.org/license/bsd-3-clause",
    },
    SpdxLicense {
        id: "BSD-2-Clause",
        title: "BSD 2-Clause License",
        url: "https://opensource.org/license/bsd-2-clause",
    },
    SpdxLicense {
        id: "ISC",
        title: "ISC License",
        url: "https://opensource.org/license/isc-license-txt",
    },
    SpdxLicense {
        id: "0BSD",
        title: "BSD Zero Clause License",
        url: "https://opensource.org/license/0bsd",
    },
    SpdxLicense {
        id: "Zlib",
        title: "zlib License",
        url: "https://opensource.org/license/zlib",
    },
    SpdxLicense {
        id: "CC0-1.0",
        title: "Creative Commons Zero 1.0",
        url: "https://creativecommons.org/publicdomain/zero/1.0/",
    },
    SpdxLicense {
        id: "Unlicense",
        title: "The Unlicense",
        url: "https://unlicense.org/",
    },
];

/// The app an about dialog tells of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct About {
    /// The icon's name in the icon theme, as the app id.
    pub icon: String,
    pub name: String,
    pub version: String,
    /// Optional author or developer metadata (not shown on the about sheet).
    pub developer: String,
    pub website: Option<String>,
    pub issues: Option<String>,
    /// The license, as `GPL-3.0-or-later`.
    pub license: String,
    pub copyright: String,
    /// Short description of the app shown under its version.
    pub comments: String,
    /// Translator credits shown in a credits section when non-empty.
    pub translators: String,
}

impl About {
    /// Sets the themed icon name shown at the top of the about dialog.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = icon.into();
        self
    }

    /// Sets the application display name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Sets the application version string.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Sets the author or developer metadata.
    pub fn developer(mut self, developer: impl Into<String>) -> Self {
        self.developer = developer.into();
        self
    }

    /// Sets the homepage URL shown in the about dialog.
    pub fn website(mut self, website: impl Into<String>) -> Self {
        self.website = Some(website.into());
        self
    }

    /// Sets the issue-tracker URL shown in the about dialog.
    pub fn issues(mut self, issues: impl Into<String>) -> Self {
        self.issues = Some(issues.into());
        self
    }

    /// Sets the SPDX license identifier (for example `"MIT OR Apache-2.0"`).
    pub fn license(mut self, license: impl Into<String>) -> Self {
        self.license = license.into();
        self
    }

    /// Sets the copyright line shown in the Legal subpage of the about dialog.
    pub fn copyright(mut self, copyright: impl Into<String>) -> Self {
        self.copyright = copyright.into();
        self
    }

    /// Sets the short description displayed below the version.
    pub fn comments(mut self, comments: impl Into<String>) -> Self {
        self.comments = comments.into();
        self
    }

    /// Sets translator credits shown in the credits section when non-empty.
    pub fn translators(mut self, translators: impl Into<String>) -> Self {
        self.translators = translators.into();
        self
    }
}

/// Builds an [`About`] populated from the calling crate's Cargo package
/// metadata (`CARGO_PKG_VERSION`, `CARGO_PKG_AUTHORS`, `CARGO_PKG_DESCRIPTION`,
/// `CARGO_PKG_LICENSE`, `CARGO_PKG_HOMEPAGE` / `CARGO_PKG_REPOSITORY`).
///
/// Leaves `name` and `icon` empty so [`crate::Program::about`] fills them from
/// [`crate::Program::name`] and [`crate::Program::new`]; chain `.name(...)` or
/// `.icon(...)` to override either.
#[macro_export]
macro_rules! about {
    () => {{
        let raw_author = ::core::option_env!("CARGO_PKG_AUTHORS")
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        let developer = match raw_author.split_once('<') {
            ::core::option::Option::Some((person, _)) => person.trim(),
            ::core::option::Option::None => raw_author.trim(),
        };
        let mut about = $crate::About::default()
            .version(::core::env!("CARGO_PKG_VERSION"))
            .developer(developer)
            .license(::core::option_env!("CARGO_PKG_LICENSE").unwrap_or(""))
            .comments(::core::option_env!("CARGO_PKG_DESCRIPTION").unwrap_or(""));
        if let ::core::option::Option::Some(url) = ::core::option_env!("CARGO_PKG_HOMEPAGE")
            .filter(|s| !s.is_empty())
            .or_else(|| ::core::option_env!("CARGO_PKG_REPOSITORY").filter(|s| !s.is_empty()))
        {
            about = about.website(url);
        }
        about
    }};
}

/// A dialog telling of `about`'s app: its icon, name, version pill, links that
/// tell `open` what to open, and a Legal subpage for copyright and license
/// links; a button closing it tells `close`.
#[track_caller]
pub fn about_dialog<M: Clone + 'static>(
    about: &About,
    close: M,
    open: impl Fn(String) -> M,
) -> View<M> {
    about_dialog_sink(about, Sink::Tell(close), |uri| Sink::Tell(open(uri)))
}

#[track_caller]
pub(crate) fn about_dialog_sink<M: Clone + 'static>(
    about: &About,
    close: Sink<M>,
    open: impl Fn(String) -> Sink<M>,
) -> View<M> {
    let has_legal = !about.copyright.trim().is_empty() || !about.license.trim().is_empty();
    let main_page = about_main_page(about, close.clone(), &open, has_legal);
    let body = if has_legal {
        let legal_page = about_legal_page(about, close.clone(), &open);
        owned_tabs_stack(ABOUT_MAIN_PAGE, [main_page, legal_page])
            .slide(Spring::QUICK, Axis::Across)
            .into()
    } else {
        main_page
    };
    about_sheet(body, close)
}

#[track_caller]
fn about_header<M: Clone>(
    title: String,
    back_target: Option<&'static str>,
    close: Sink<M>,
) -> View<M> {
    let close_inset = ((DIALOG_HEADER - crate::window_buttons::CIRCLE) / 2.0).floor();
    let close_btn = crate::window_buttons::close_button_sink(close)
        .align(Align::End, Align::Center)
        .margin(Insets {
            right: close_inset,
            ..Insets::default()
        })
        .key("close");
    let back_btn = back_target.map(|target| {
        let back_inset = ((DIALOG_HEADER - crate::density::density_metrics().small_button) / 2.0)
            .floor()
            .max(0.0);
        let mut button: View<M> = icon_button("go-previous-symbolic", tr!("back"))
            .flat()
            .small()
            .align(Align::Start, Align::Center)
            .margin(Insets {
                left: back_inset,
                ..Insets::default()
            })
            .focus_on_show()
            .key("back")
            .into();
        button.handlers_mut().switch_page = Some(Key::of(target));
        button
    });
    let heading = label(title)
        .font(Font::HEADING)
        .ellipsize()
        .align(Align::Center, Align::Center)
        .margin(Insets::x(HEADER_TITLE_SIDES));
    crate::overlay![..back_btn, heading, close_btn]
        .min_size(0.0, DIALOG_HEADER)
        .window_handle()
        .key("header")
        .into()
}

#[track_caller]
fn about_scroll<M>(content: View<M>) -> View<M> {
    scroll(Axis::Down, content)
        .bar_ends_with_corners(
            (0.0, crate::view::CornerClearance::None),
            (0.0, crate::view::CornerClearance::Scaled(SHEET_RADIUS)),
        )
        .max_content_size(DIALOG_MOST)
        .into()
}

#[track_caller]
fn about_sheet<M: Clone + 'static>(body: View<M>, close: Sink<M>) -> View<M> {
    let mut sheet = modal_sheet(ABOUT_WIDTH);
    sheet.kind = Kind::Overlay(vec![body]);
    let access = sheet.handlers.access_mut();
    access.role.get_or_insert(Role::Dialog);
    access.name.get_or_insert_with(|| tr!("about"));
    let sheet = close.attach_shortcut(sheet, "Escape");
    wrap_scrim(sheet, true, None)
}

#[track_caller]
fn about_links<M: Clone + 'static>(
    about: &About,
    open: &impl Fn(String) -> Sink<M>,
) -> Option<View<M>> {
    let link = |title: String, uri: &Option<String>| {
        uri.as_ref().map(|uri| {
            View::from(
                list_row(title)
                    .suffix(icon("external-link-symbolic", LINK_ICON))
                    .key(uri.clone())
                    .with_view(|view| open(uri.clone()).attach_press(view)),
            )
        })
    };
    let links: Vec<View<M>> = [
        link(tr!("website"), &about.website),
        link(tr!("report-an-issue"), &about.issues),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!links.is_empty()).then(|| {
        card_list(links)
            .margin(Insets {
                top: 12.0,
                ..Insets::default()
            })
            .into()
    })
}

#[track_caller]
fn about_translators<M>(translators: &str) -> Option<View<M>> {
    (!translators.is_empty()).then(|| {
        crate::column![
            label(tr!("translators"))
                .font(Font::HEADING)
                .align(Align::Center, Align::Start),
            label(translators.to_owned())
                .opacity(DIM)
                .wrap()
                .centered()
                .align(Align::Center, Align::Start),
        ]
        .spacing(4.0)
        .margin(Insets {
            top: 12.0,
            ..Insets::default()
        })
        .into()
    })
}

#[track_caller]
fn about_legal_row<M: Clone + 'static>(has_legal: bool) -> Option<View<M>> {
    has_legal.then(|| {
        let row: View<M> = list_row(tr!("legal"))
            .suffix(icon("go-next-symbolic", LINK_ICON))
            .key("legal-row")
            .with_view(|mut view| {
                view.handlers_mut().switch_page = Some(Key::of(ABOUT_LEGAL_PAGE));
                view
            })
            .into();
        card_list([row])
            .margin(Insets {
                top: 12.0,
                ..Insets::default()
            })
            .into()
    })
}

#[track_caller]
fn about_main_page<M: Clone + 'static>(
    about: &About,
    close: Sink<M>,
    open: &impl Fn(String) -> Sink<M>,
    has_legal: bool,
) -> View<M> {
    let version = (!about.version.is_empty()).then(|| {
        badge(about.version.clone(), BadgeKind::Accent)
            .align(Align::Center, Align::Start)
            .key("version")
    });
    let comments = (!about.comments.is_empty()).then(|| {
        label(about.comments.clone())
            .opacity(DIM)
            .wrap()
            .centered()
            .align(Align::Center, Align::Start)
    });
    let content = crate::column![
        themed_icon(
            [
                about.icon.clone(),
                "application-x-executable-symbolic".to_owned(),
            ],
            APP_ICON,
        )
        .align(Align::Center, Align::Start),
        label(about.name.clone())
            .font(Font::TITLE)
            .wrap()
            .centered()
            .align(Align::Center, Align::Start),
        ..version,
        ..comments,
        ..about_links(about, open),
        ..about_translators(&about.translators),
        ..about_legal_row(has_legal),
    ]
    .spacing(6.0)
    .margin(Insets::all(24.0));
    crate::column![
        about_header(tr!("about"), None, close),
        about_scroll(content.into()).expand().key("content"),
    ]
    .key(ABOUT_MAIN_PAGE)
    .into()
}

#[track_caller]
fn about_legal_page<M: Clone + 'static>(
    about: &About,
    close: Sink<M>,
    open: &impl Fn(String) -> Sink<M>,
) -> View<M> {
    let copyright = about.copyright.trim();
    let copyright = (!copyright.is_empty()).then(|| {
        label(copyright.to_owned())
            .wrap()
            .align(Align::Start, Align::Start)
    });
    let warranty = label(tr!("legal-no-warranty"))
        .opacity(DIM)
        .wrap()
        .align(Align::Start, Align::Start);
    let license = legal_license_section(&about.license, open);
    let content = crate::column![..copyright, warranty, ..license]
        .spacing(12.0)
        .margin(Insets::all(24.0));
    let mut page: View<M> = crate::column![
        about_header(tr!("legal"), Some(ABOUT_MAIN_PAGE), close),
        about_scroll(content.into()).expand().key("content"),
    ]
    .key(ABOUT_LEGAL_PAGE)
    .into();
    page.handlers_mut()
        .key_switch
        .push((Keysym::Escape, Key::of(ABOUT_MAIN_PAGE)));
    page
}

fn lookup_spdx(token: &str) -> Option<&'static SpdxLicense> {
    let trimmed = token.trim().trim_matches(|c| c == '(' || c == ')').trim();
    let canonical = match trimmed {
        "GPL-3.0+" => "GPL-3.0-or-later",
        "GPL-3.0" => "GPL-3.0-only",
        "GPL-2.0+" => "GPL-2.0-or-later",
        "GPL-2.0" => "GPL-2.0-only",
        "LGPL-3.0+" => "LGPL-3.0-or-later",
        "LGPL-3.0" => "LGPL-3.0-only",
        other => other,
    };
    SPDX_LICENSES
        .iter()
        .find(|entry| entry.id.eq_ignore_ascii_case(canonical))
}

fn resolve_spdx_expression(expression: &str) -> (Vec<&'static SpdxLicense>, Vec<&str>) {
    let mut resolved = Vec::new();
    let mut unknown = Vec::new();
    for or_part in expression.split(" OR ") {
        for token in or_part.split(" AND ") {
            let trimmed = token.trim().trim_matches(|c| c == '(' || c == ')').trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(license) = lookup_spdx(trimmed) {
                if !resolved
                    .iter()
                    .any(|seen: &&SpdxLicense| seen.id == license.id)
                {
                    resolved.push(license);
                }
            } else {
                unknown.push(trimmed);
            }
        }
    }
    (resolved, unknown)
}

#[track_caller]
fn legal_license_section<M: Clone + 'static>(
    raw_license: &str,
    open: &impl Fn(String) -> Sink<M>,
) -> Option<View<M>> {
    let trimmed = raw_license.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (resolved, unknown) = resolve_spdx_expression(trimmed);
    let rows: Vec<View<M>> = resolved
        .into_iter()
        .map(|entry| {
            View::from(
                list_row(entry.title)
                    .subtitle(entry.id)
                    .suffix(icon("external-link-symbolic", LINK_ICON))
                    .key(("license", entry.id))
                    .with_view(|view| open(entry.url.to_owned()).attach_press(view)),
            )
        })
        .collect();
    let fallback_text = if rows.is_empty() {
        Some(trimmed.to_owned())
    } else if !unknown.is_empty() {
        Some(unknown.join(", "))
    } else {
        None
    };
    let fallback = fallback_text.map(|text| {
        label(text)
            .opacity(DIM)
            .wrap()
            .align(Align::Start, Align::Start)
    });
    Some(
        crate::column![
            label(tr!("license"))
                .font(Font::HEADING)
                .align(Align::Start, Align::Start),
            ..(!rows.is_empty()).then(|| card_list(rows)),
            ..fallback,
        ]
        .spacing(8.0)
        .margin(Insets {
            top: 4.0,
            ..Insets::default()
        })
        .into(),
    )
}

#[cfg(test)]
mod tests;
