//! App icons: Meridian's mark and Settings in hicolor, plus free sculpted
//! silhouettes for Meridian's ecosystem and desktop applications in
//! `Meridian/scalable/apps`.

mod browsers;
mod communication;
mod development;
mod ecosystem;
mod gaming;
mod graphics;
mod media;
mod office;
mod security_system;

use std::{fs, io, path::Path};

use crate::{
    draw::{circ, ground_shadow, inner_top_rim, involute_gear, subtle_contour_stroke, svg},
    theme::Theme,
    tones::{
        Tones,
        graphite::{BASE, DEEP, HI, INK, LIGHT, MID_DARK, PAGE},
    },
};

pub type AppIcon = (&'static str, String);
pub type AliasGroup = (&'static str, &'static [&'static str]);

/// A vertical two-stop linear gradient inside `<defs>`.
pub fn vgrad(id: &str, top: &str, bottom: &str) -> String {
    format!(
        r#"<defs><linearGradient id="{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{top}"/><stop offset="100%" stop-color="{bottom}"/></linearGradient></defs>"#
    )
}

/// A diagonal top-left to bottom-right linear gradient inside `<defs>`.
pub fn dgrad(id: &str, top_left: &str, bottom_right: &str) -> String {
    format!(
        r#"<defs><linearGradient id="{id}" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{top_left}"/><stop offset="100%" stop-color="{bottom_right}"/></linearGradient></defs>"#
    )
}

/// A vertical three-stop linear gradient inside `<defs>`.
pub fn vgrad3(id: &str, top: &str, mid: &str, bottom: &str) -> String {
    format!(
        r#"<defs><linearGradient id="{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{top}"/><stop offset="52%" stop-color="{mid}"/><stop offset="100%" stop-color="{bottom}"/></linearGradient></defs>"#
    )
}

/// A dark graphite metallic vertical gradient (`DEEP -> MID_DARK`).
pub fn dark_metal(id: &str) -> String {
    vgrad(id, DEEP, MID_DARK)
}

/// A brushed silver metallic vertical gradient (`HI -> PAGE -> LIGHT`).
pub fn silver_metal(id: &str) -> String {
    vgrad3(id, HI, PAGE, LIGHT)
}

/// A sculpted satin silhouette filled with a vertical gradient, clipped inner
/// top rim, and subtle bottom-weighted outer contour stroke.
pub fn satin_shape(id: &str, path_d: &str, top: &str, bottom: &str, contour: &str) -> String {
    vgrad(id, top, bottom)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, "#ffffff", 0.34, 1.5, None)
        + &subtle_contour_stroke(id, path_d, contour, 0.10, 0.28, 0.75, None)
}

const NEAR_ARCH: &str = "M7.5 52.2V30A14.5 14.5 0 0 1 36.5 30V52.2A1.8 1.8 0 0 1 34.7 54H29.3A1.8 1.8 0 0 1 27.5 52.2V30A5.5 5.5 0 0 0 16.5 30V52.2A1.8 1.8 0 0 1 14.7 54H9.3A1.8 1.8 0 0 1 7.5 52.2Z";
const FAR_ARCH: &str = "M27.5 52.2V30A14.5 14.5 0 0 1 56.5 30V52.2A1.8 1.8 0 0 1 54.7 54H49.3A1.8 1.8 0 0 1 47.5 52.2V30A5.5 5.5 0 0 0 36.5 30V52.2A1.8 1.8 0 0 1 34.7 54H29.3A1.8 1.8 0 0 1 27.5 52.2Z";

fn mark() -> String {
    let shadow = ground_shadow("m", 32.0, 52.0, 21.0, 2.0, 0.20);
    let far_rim = inner_top_rim("mf", FAR_ARCH, "#ffffff", 0.45, 1.4, None);
    let near_rim = inner_top_rim("mn", NEAR_ARCH, HI, 0.40, 1.4, None);
    format!(
        r#"<defs><linearGradient id="mf" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{PAGE}"/><stop offset="100%" stop-color="{BASE}"/></linearGradient><linearGradient id="mn" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{DEEP}"/><stop offset="100%" stop-color="{MID_DARK}"/></linearGradient><clipPath id="cfar"><path d="{FAR_ARCH}"/></clipPath></defs>{shadow}<g transform="translate(0 -2.75)"><g clip-path="url(#cfar)"><path d="{FAR_ARCH}" fill="url(#mf)"/><path d="{NEAR_ARCH}" fill="{INK}" opacity="0.22" transform="translate(2.0 0.6)"/></g>{far_rim}<path d="{NEAR_ARCH}" fill="url(#mn)"/>{near_rim}</g>"#
    )
}

fn settings() -> String {
    let slate = Tones::app("slate");
    let gear = involute_gear(32.0, 32.0, 20.2, 26.0, 9);
    let hole = circ(32.0, 32.0, 8.2);
    let ring = circ(32.0, 32.0, 14.8);
    let shadow = ground_shadow("s", 32.0, 58.5, 20.0, 2.0, 0.22);
    let rim = inner_top_rim("sg", &gear, &slate.pale, 0.44, 1.5, None);
    let contour = subtle_contour_stroke("sg", &gear, &slate.ink, 0.12, 0.32, 0.7, None);
    format!(
        r#"<defs><linearGradient id="sg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{light}"/><stop offset="55%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><linearGradient id="sd" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{ink}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>{shadow}<path d="{gear}{hole}" fill="url(#sg)" fill-rule="evenodd"/>{rim}{contour}<path d="{ring}{hole}" fill="url(#sd)" fill-rule="evenodd"/><circle cx="32" cy="32" r="14.8" fill="none" stroke="{ink}" stroke-opacity="0.30" stroke-width="0.8"/><circle cx="32" cy="32" r="8.2" fill="none" stroke="{pale}" stroke-opacity="0.38" stroke-width="0.8"/>"#,
        light = slate.light,
        base = slate.base,
        deep = slate.deep,
        ink = slate.ink,
        pale = slate.pale,
    )
}

fn all_icons() -> Vec<AppIcon> {
    let mut out = Vec::new();
    out.extend(ecosystem::icons());
    out.extend(browsers::icons());
    out.extend(communication::icons());
    out.extend(development::icons());
    out.extend(media::icons());
    out.extend(graphics::icons());
    out.extend(office::icons());
    out.extend(gaming::icons());
    out.extend(security_system::icons());
    out
}

fn all_links() -> Vec<AliasGroup> {
    let mut out = Vec::new();
    out.extend_from_slice(ecosystem::LINKS);
    out.extend_from_slice(browsers::LINKS);
    out.extend_from_slice(communication::LINKS);
    out.extend_from_slice(development::LINKS);
    out.extend_from_slice(media::LINKS);
    out.extend_from_slice(graphics::LINKS);
    out.extend_from_slice(office::LINKS);
    out.extend_from_slice(gaming::LINKS);
    out.extend_from_slice(security_system::LINKS);
    out
}

/// Writes Meridian's mark and Settings into `apps` (hicolor), and writes all
/// theme app icons plus symlinks into `Meridian/scalable/apps`.
pub fn write(theme: &Theme, apps: &Path) -> io::Result<()> {
    fs::write(apps.join("meridian.svg"), svg(&mark(), 64))?;
    fs::write(
        apps.join("io.github.meridian_de.settings.svg"),
        svg(&settings(), 64),
    )?;

    theme.clear("scalable", "apps")?;
    for (name, body) in all_icons() {
        theme.write("scalable", "apps", name, &svg(&body, 64))?;
    }
    for (target, aliases) in all_links() {
        for alias in aliases {
            theme.link("scalable", "apps", alias, target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use resvg::usvg;

    use super::*;

    #[test]
    fn app_icon_names_and_aliases_are_unique_and_valid_svgs() {
        let icons = all_icons();
        let mut canonical = HashSet::new();
        for (name, body) in &icons {
            assert!(
                canonical.insert(*name),
                "duplicate canonical app icon: {name}"
            );
            let doc = svg(body, 64);
            assert!(!doc.contains("var(--"), "{name}: unresolved CSS var");
            assert!(!doc.contains("<text"), "{name}: embedded <text>");
            assert!(!doc.contains("<filter"), "{name}: SVG filter");
            assert!(
                !(doc.contains("<rect") && (doc.contains("rx=") || doc.contains("ry="))),
                "{name}: circular <rect rx> instead of draw::rr"
            );
            usvg::Tree::from_data(doc.as_bytes(), &usvg::Options::default())
                .unwrap_or_else(|err| panic!("{name}: usvg parse failed: {err}"));
        }

        let mut seen_aliases = HashSet::new();
        for (target, aliases) in all_links() {
            assert!(
                canonical.contains(target) || target.starts_with("../"),
                "app alias target missing: {target}"
            );
            for alias in aliases {
                assert!(
                    !canonical.contains(alias),
                    "app alias collides with canonical icon: {alias}"
                );
                assert!(seen_aliases.insert(*alias), "duplicate app alias: {alias}");
            }
        }
    }
}
