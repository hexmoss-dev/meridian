//! Orthographic front-elevation hardware devices in sculpted satin graphite,
//! with accent color on lit screens and status lights in Meridian green or
//! pink. The 24 px set uses a simplified two-plane vertical gradient and top
//! bevel without grounding shadows; at 16 px each device uses its symbolic
//! silhouette in mid graphite.

use std::{fmt::Write as _, io};

use crate::{
    draw::{
        circ, f2, fill, fill_class, fill_with, ground_shadow, inner_top_rim, line, num, rect, rr,
        stop_color, subtle_contour_stroke, svg,
    },
    marks::{arc_band, capsule},
    theme::Theme,
    tones::{Tones, class, graphite as gr},
};

const LINKS: [(&str, &str); 23] = [
    ("computer", "computer-laptop"),
    ("computer", "laptop"),
    ("computer", "blueman-laptop"),
    ("drive-harddisk", "drive-harddisk-solidstate"),
    ("drive-harddisk", "drive-harddisk-usb"),
    ("drive-removable-media", "media-removable"),
    ("media-flash", "media-memory"),
    ("media-flash", "media-flash-memory-stick"),
    ("media-flash", "media-flash-sd-mmc"),
    ("microphone", "audio-input-microphone"),
    ("printer", "printer-network"),
    ("printer", "gnome-dev-printer-new"),
    ("modem", "network-modem"),
    ("battery", "gnome-dev-battery"),
    ("cpu", "device_cpu"),
    ("gnome-dev-memory", "memory"),
    ("gnome-dev-memory", "device_mem"),
    ("audio-card", "soundcard"),
    ("network-wired", "gnome-dev-ethernet"),
    ("network-wired", "lan-segment"),
    ("network-wireless", "gnome-dev-wavelan"),
    ("network-card", "device_pci"),
    ("bluetooth", "blueman-device"),
];

const SYMBOLIC_ALIASES: [(&str, &str); 11] = [
    ("battery", "battery-full"),
    ("uninterruptible-power-supply", "battery-full"),
    ("cpu", "application-x-firmware"),
    ("gnome-dev-memory", "application-x-firmware"),
    ("audio-card", "audio-speakers"),
    ("input-touchpad", "input-tablet"),
    ("video-television", "video-display"),
    ("pda", "phone"),
    ("network-card", "network-wired"),
    ("media-tape", "drive-harddisk"),
    ("drive-harddisk-ieee1394", "drive-harddisk"),
];

const GLASS_BEZEL: &str = "#1d2228";
const LENS_DEEP: &str = "#191d22";
const LENS_PUPIL: &str = "#12161b";

struct Metal {
    defs: String,
    dark: String,
    silver: String,
    screen: String,
    glint: String,
}

struct Metal24 {
    defs: String,
    dark: String,
    silver: String,
    screen: String,
}

struct LensSpec {
    cx: f64,
    cy: f64,
    ring: f64,
    barrel: f64,
    glass: f64,
    pupil: f64,
    glint_off: f64,
    glint_r: f64,
}

struct Pen {
    accent: Tones,
    amber: Tones,
    blue: Tones,
    lit: String,
    recording: String,
}

impl Pen {
    fn metal_defs(&self, prefix: &str) -> Metal {
        let dark_id = format!("{prefix}d");
        let silver_id = format!("{prefix}s");
        let screen_id = format!("{prefix}a");
        let glint_id = format!("{prefix}g");
        let light_stop = stop_color(&self.accent.light, Some(class::LIGHT));
        let base_stop = stop_color(&self.accent.base, Some(class::BASE));
        let deep_stop = stop_color(&self.accent.deep, Some(class::DEEP));
        let defs = format!(
            concat!(
                "<defs>",
                r#"<linearGradient id="{dark_id}" x1="0" y1="0" x2="0" y2="1">"#,
                r#"<stop offset="0%" stop-color="{deep}"/><stop offset="100%" stop-color="{mid_dark}"/>"#,
                "</linearGradient>",
                r#"<linearGradient id="{silver_id}" x1="0" y1="0" x2="0" y2="1">"#,
                r#"<stop offset="0%" stop-color="{hi}"/><stop offset="50%" stop-color="{page}"/><stop offset="100%" stop-color="{light}"/>"#,
                "</linearGradient>",
                r#"<linearGradient id="{screen_id}" x1="0" y1="0" x2="1" y2="1">"#,
                r#"<stop offset="0%" {light_stop}/><stop offset="55%" {base_stop}/><stop offset="100%" {deep_stop}/>"#,
                "</linearGradient>",
                r#"<linearGradient id="{glint_id}" x1="0" y1="0" x2="0.8" y2="1">"#,
                r##"<stop offset="0%" stop-color="#ffffff" stop-opacity="0.14"/><stop offset="100%" stop-color="#ffffff" stop-opacity="0"/>"##,
                "</linearGradient>",
                "</defs>",
            ),
            dark_id = dark_id,
            silver_id = silver_id,
            screen_id = screen_id,
            glint_id = glint_id,
            light_stop = light_stop,
            base_stop = base_stop,
            deep_stop = deep_stop,
            deep = gr::DEEP,
            mid_dark = gr::MID_DARK,
            hi = gr::HI,
            page = gr::PAGE,
            light = gr::LIGHT,
        );
        Metal {
            defs,
            dark: format!("url(#{dark_id})"),
            silver: format!("url(#{silver_id})"),
            screen: format!("url(#{screen_id})"),
            glint: format!("url(#{glint_id})"),
        }
    }

    fn metal_defs24(&self, prefix: &str) -> Metal24 {
        let dark_id = format!("{prefix}d");
        let silver_id = format!("{prefix}s");
        let screen_id = format!("{prefix}a");
        let light_stop = stop_color(&self.accent.light, Some(class::LIGHT));
        let base_stop = stop_color(&self.accent.base, Some(class::BASE));
        let deep_stop = stop_color(&self.accent.deep, Some(class::DEEP));
        let defs = format!(
            concat!(
                "<defs>",
                r#"<linearGradient id="{dark_id}" x1="0" y1="0" x2="0" y2="1">"#,
                r#"<stop offset="0%" stop-color="{deep}"/><stop offset="100%" stop-color="{mid_dark}"/>"#,
                "</linearGradient>",
                r#"<linearGradient id="{silver_id}" x1="0" y1="0" x2="0" y2="1">"#,
                r#"<stop offset="0%" stop-color="{hi}"/><stop offset="100%" stop-color="{light}"/>"#,
                "</linearGradient>",
                r#"<linearGradient id="{screen_id}" x1="0" y1="0" x2="1" y2="1">"#,
                r#"<stop offset="0%" {light_stop}/><stop offset="55%" {base_stop}/><stop offset="100%" {deep_stop}/>"#,
                "</linearGradient>",
                "</defs>",
            ),
            dark_id = dark_id,
            silver_id = silver_id,
            screen_id = screen_id,
            light_stop = light_stop,
            base_stop = base_stop,
            deep_stop = deep_stop,
            deep = gr::DEEP,
            mid_dark = gr::MID_DARK,
            hi = gr::HI,
            light = gr::LIGHT,
        );
        Metal24 {
            defs,
            dark: format!("url(#{dark_id})"),
            silver: format!("url(#{silver_id})"),
            screen: format!("url(#{screen_id})"),
        }
    }

    fn status_led(cx: f64, cy: f64, r: f64, color: &str) -> String {
        let x = f2(cx);
        let y = f2(cy);
        let halo_r = f2(r + 1.0);
        let sock_r = f2(r + 0.4);
        let led_r = f2(r);
        let spec_x = f2(cx - r * 0.25);
        let spec_y = f2(cy - r * 0.25);
        let pinpoint_r = f2(r * 0.30);
        format!(
            concat!(
                r#"<circle cx="{x}" cy="{y}" r="{halo_r}" fill="{color}" opacity="0.18"/>"#,
                r#"<circle cx="{x}" cy="{y}" r="{sock_r}" fill="{ink}" opacity="0.5"/>"#,
                r#"<circle cx="{x}" cy="{y}" r="{led_r}" fill="{color}"/>"#,
                r##"<circle cx="{spec_x}" cy="{spec_y}" r="{pinpoint_r}" fill="#ffffff" opacity="0.65"/>"##,
            ),
            x = x,
            y = y,
            halo_r = halo_r,
            sock_r = sock_r,
            led_r = led_r,
            spec_x = spec_x,
            spec_y = spec_y,
            pinpoint_r = pinpoint_r,
            color = color,
            ink = gr::INK,
        )
    }

    fn clip(id: &str, path_d: &str, body: &str) -> String {
        format!(
            r#"<defs><clipPath id="{id}"><path d="{path_d}"/></clipPath></defs><g clip-path="url(#{id})">{body}</g>"#,
        )
    }

    fn circle(cx: f64, cy: f64, r: f64, color: &str) -> String {
        format!(
            r#"<circle cx="{}" cy="{}" r="{}" fill="{color}"/>"#,
            f2(cx),
            f2(cy),
            f2(r),
        )
    }

    fn circle_op(cx: f64, cy: f64, r: f64, color: &str, opacity: f64) -> String {
        format!(
            r#"<circle cx="{}" cy="{}" r="{}" fill="{color}" opacity="{}"/>"#,
            f2(cx),
            f2(cy),
            f2(r),
            num(opacity),
        )
    }

    fn circle_stroke(cx: f64, cy: f64, r: f64, color: &str, opacity: f64, width: f64) -> String {
        format!(
            r#"<circle cx="{}" cy="{}" r="{}" fill="none" stroke="{color}" stroke-opacity="{}" stroke-width="{}"/>"#,
            f2(cx),
            f2(cy),
            f2(r),
            num(opacity),
            num(width),
        )
    }

    fn stroke_op(d: &str, color: &str, opacity: f64, width: f64) -> String {
        format!(
            r#"<path d="{d}" fill="none" stroke="{color}" stroke-opacity="{}" stroke-width="{}"/>"#,
            num(opacity),
            num(width),
        )
    }

    fn stroke_cap(d: &str, color: &str, opacity: f64, width: f64) -> String {
        format!(
            r#"<path d="{d}" fill="none" stroke="{color}" stroke-opacity="{}" stroke-width="{}" stroke-linecap="round"/>"#,
            num(opacity),
            num(width),
        )
    }

    fn lens_grad(&self, id: &str) -> String {
        format!(
            concat!(
                "<defs>",
                r#"<radialGradient id="{id}" cx="36%" cy="34%" r="65%">"#,
                r#"<stop offset="0%" stop-color="{tint}" stop-opacity="0.38"/>"#,
                r#"<stop offset="50%" stop-color="{ink}"/>"#,
                r#"<stop offset="100%" stop-color="{deep}"/>"#,
                "</radialGradient>",
                "</defs>",
            ),
            id = id,
            tint = self.blue.light,
            ink = gr::INK,
            deep = LENS_DEEP,
        )
    }

    fn tone_grad(id: &str, tones: &Tones) -> String {
        format!(
            concat!(
                "<defs>",
                r#"<linearGradient id="{id}" x1="0" y1="0" x2="0" y2="1">"#,
                r#"<stop offset="0%" stop-color="{light}"/>"#,
                r#"<stop offset="55%" stop-color="{base}"/>"#,
                r#"<stop offset="100%" stop-color="{deep}"/>"#,
                "</linearGradient>",
                "</defs>",
            ),
            id = id,
            light = tones.light,
            base = tones.base,
            deep = tones.deep,
        )
    }

    fn pcie_card_base64(&self, prefix: &str, split_fingers: bool) -> (String, String) {
        let m = self.metal_defs(prefix);
        let bracket = concat!(
            "M6.8 12H10.8C11.8 12 12.5 12.7 12.5 13.7V50.2",
            "C12.5 51.2 11.7 52 10.7 52H9.6C8.6 52 7.8 51.2 7.8 50.2",
            "V16.2H6.8C5.8 16.2 5 15.4 5 14.4V13.8C5 12.8 5.8 12 6.8 12Z",
        );
        let pcb = rr(12.0, 15.0, 47.0, 30.5, 5.0);
        let edge_tab = rr(20.0, 44.2, 32.0, 6.0, 1.8);
        let mut fingers = String::new();
        for (idx, x) in [22.2, 25.8, 29.4, 33.0, 36.6, 40.2, 43.8, 47.4]
            .into_iter()
            .enumerate()
        {
            if split_fingers && idx == 3 {
                continue;
            }
            fingers.push_str(&fill(&rr(x, 45.2, 2.2, 4.4, 0.6), "url(#gold)"));
        }
        let body = m.defs
            + &Self::tone_grad("gold", &self.amber)
            + &ground_shadow(prefix, 32.0, 53.0, 24.5, 2.0, 0.18)
            + &fill(&edge_tab, &m.dark)
            + &fingers
            + &fill(&pcb, &m.dark)
            + &inner_top_rim("2", &pcb, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("2", &pcb, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(bracket, &m.silver)
            + &inner_top_rim("1", bracket, "#ffffff", 0.58, 1.3, None)
            + &subtle_contour_stroke("1", bracket, gr::DEEP, 0.14, 0.34, 0.7, None);
        (m.silver, body)
    }

    fn pcie_card_base24(&self, prefix: &str, split_fingers: bool) -> (String, String) {
        let m = self.metal_defs24(prefix);
        let pcb = rr(4.8, 5.5, 17.2, 12.0, 2.0);
        let fingers = if split_fingers {
            fill(&rr(8.2, 17.2, 3.4, 2.0, 0.5), &self.amber.base)
                + &fill(&rr(13.0, 17.2, 6.2, 2.0, 0.5), &self.amber.base)
        } else {
            fill(&rr(8.2, 17.2, 10.6, 2.0, 0.6), &self.amber.base)
        };
        let body = m.defs
            + &fingers
            + &fill(&pcb, &m.dark)
            + &inner_top_rim("1", &pcb, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(2.0, 4.5, 3.0, 1.8, 0.6), &m.silver)
            + &fill(&rr(3.2, 4.5, 1.8, 15.0, 0.7), &m.silver);
        (m.silver, body)
    }

    fn coated_lens(spec: &LensSpec, silver: &str, lens_id: &str) -> String {
        Self::circle(spec.cx, spec.cy, spec.ring, silver)
            + &Self::circle_stroke(spec.cx, spec.cy, spec.ring, gr::INK, 0.32, 0.8)
            + &Self::circle(spec.cx, spec.cy, spec.barrel, gr::INK)
            + &Self::circle(spec.cx, spec.cy, spec.glass, &format!("url(#{lens_id})"))
            + &Self::circle(spec.cx, spec.cy, spec.pupil, LENS_PUPIL)
            + &Self::circle_op(
                spec.cx - spec.glint_off,
                spec.cy - spec.glint_off,
                spec.glint_r,
                "#ffffff",
                0.72,
            )
    }

    fn lock_badge64(id: &str, cx: f64, cy: f64, r: f64) -> String {
        let disc = circ(cx, cy, r);
        let padlock = concat!(
            "M-4.6 -1.2H-3.4V-3.1A3.4 3.4 0 0 1 3.4 -3.1V-1.2H4.6",
            "C5.6 -1.2 6 -0.8 6 0.2V4.6C6 5.6 5.6 6 4.6 6H-4.6",
            "C-5.6 6 -6 5.6 -6 4.6V0.2C-6 -0.8 -5.6 -1.2 -4.6 -1.2Z",
            "M-1.7 -1.2V-3.1A1.7 1.7 0 0 1 1.7 -3.1V-1.2Z",
            "M0 0.6A1.25 1.25 0 0 1 0.62 2.94L0.62 4.15",
            "A0.62 0.62 0 0 1 -0.62 4.15L-0.62 2.94A1.25 1.25 0 0 1 0 0.6Z",
        );
        fill(&disc, gr::INK)
            + &inner_top_rim(id, &disc, gr::HI, 0.28, 1.2, None)
            + &subtle_contour_stroke(id, &disc, gr::HI, 0.24, 0.10, 0.7, None)
            + &format!(
                r#"<g transform="translate({} {})">{}</g>"#,
                f2(cx),
                f2(cy),
                fill_with(padlock, gr::HI, r#" fill-rule="evenodd""#),
            )
    }

    fn lock_badge24(cx: f64, cy: f64, r: f64) -> String {
        let shackle = format!(
            "M{} {}v-0.9a1.3 1.3 0 0 1 2.6 0v0.9",
            f2(cx - 1.3),
            f2(cy - 0.3),
        );
        Self::circle(cx, cy, r, gr::INK)
            + &Self::circle_stroke(cx, cy, r, gr::HI, 0.24, 0.45)
            + &line(&shackle, gr::HI, 0.9, "round")
            + &fill(&rr(cx - 2.2, cy - 0.3, 4.4, 3.0, 0.7), gr::HI)
    }

    fn chin_grad(id: &str, top_opacity: f64) -> String {
        format!(
            concat!(
                "<defs>",
                r#"<linearGradient id="{id}" x1="0" y1="0" x2="0" y2="1">"#,
                r##"<stop offset="0%" stop-color="#000000" stop-opacity="{op}"/>"##,
                r##"<stop offset="100%" stop-color="#000000" stop-opacity="0"/>"##,
                "</linearGradient>",
                "</defs>",
            ),
            id = id,
            op = num(top_opacity),
        )
    }
}

impl Pen {
    fn computer64(&self) -> String {
        let m = self.metal_defs("cmp");
        let lid = rr(10.0, 14.0, 44.0, 30.5, 4.5);
        let deck = "M5 43.5H59V46C59 48.3 57.1 50 54.5 50H9.5C6.9 50 5 48.3 5 46Z";
        let scr = rr(13.0, 17.0, 38.0, 24.5, 2.2);
        let screen_body = fill(&rect(13.0, 17.0, 38.0, 24.5), &m.screen)
            + &fill("M13 17H35L23 41.5H13Z", &m.glint);
        m.defs
            + &ground_shadow("cmp", 32.0, 51.0, 25.0, 2.0, 0.18)
            + &fill(&lid, &m.dark)
            + &inner_top_rim("1", &lid, gr::HI, 0.34, 1.4, None)
            + &subtle_contour_stroke("1", &lid, gr::INK, 0.10, 0.28, 0.75, None)
            + &fill(&rr(11.4, 15.4, 41.2, 27.7, 3.2), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
            + &fill(deck, &m.silver)
            + &inner_top_rim("2", deck, "#ffffff", 0.65, 1.4, None)
            + &subtle_contour_stroke("2", deck, gr::DEEP, 0.12, 0.30, 0.75, None)
            + &fill(
                "M26 43.5H38V44.9C38 45.7 37.3 46.3 36.5 46.3H27.5C26.7 46.3 26 45.7 26 44.9Z",
                gr::BASE,
            )
    }

    fn display64(&self) -> String {
        let m = self.metal_defs("dsp");
        let bezel = rr(5.0, 10.0, 54.0, 34.5, 4.8);
        let foot = rr(19.5, 50.8, 25.0, 3.2, 1.6);
        let scr = rr(8.0, 13.0, 48.0, 28.5, 2.4);
        let screen_body =
            fill(&rect(8.0, 13.0, 48.0, 28.5), &m.screen) + &fill("M8 13H35L21 41.5H8Z", &m.glint);
        m.defs
            + &Self::chin_grad("g1", 0.28)
            + &ground_shadow("dsp", 32.0, 54.8, 15.0, 1.8, 0.18)
            + &fill(&foot, &m.silver)
            + &inner_top_rim("1", &foot, "#ffffff", 0.55, 1.3, None)
            + &subtle_contour_stroke("1", &foot, gr::DEEP, 0.12, 0.30, 0.7, None)
            + &fill("M27.5 44H36.5L37.8 51.4H26.2Z", &m.silver)
            + &fill("M27.5 44.4H36.5L37 47.6H27Z", "url(#g1)")
            + &fill(&bezel, &m.dark)
            + &inner_top_rim("2", &bezel, gr::HI, 0.34, 1.4, None)
            + &subtle_contour_stroke("2", &bezel, gr::INK, 0.10, 0.28, 0.75, None)
            + &fill(&rr(6.5, 11.5, 51.0, 31.5, 3.5), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
    }

    fn phone64(&self) -> String {
        let m = self.metal_defs("phn");
        let body = rr(19.0, 6.0, 26.0, 52.0, 7.5);
        let scr = rr(21.5, 8.6, 21.0, 46.8, 5.2);
        let screen_body = fill(&scr, &m.screen) + &fill("M21.5 8.6H35L26 55.4H21.5Z", &m.glint);
        let pill = format!(
            r#"<path class="{}" d="{}" fill="{}" opacity="0.85"/>"#,
            class::PALE,
            rr(27.0, 51.6, 10.0, 1.8, 0.9),
            self.accent.pale,
        );
        m.defs
            + &ground_shadow("phn", 32.0, 59.0, 12.0, 1.6, 0.18)
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(20.5, 7.6, 23.0, 48.8, 6.0), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
            + &fill_with(
                &rr(28.5, 10.5, 7.0, 1.8, 0.9),
                GLASS_BEZEL,
                r#" opacity="0.72""#,
            )
            + &pill
    }

    fn tablet64(&self) -> String {
        let m = self.metal_defs("tab");
        let body = rr(10.0, 6.0, 44.0, 52.0, 7.0);
        let scr = rr(13.2, 9.2, 37.6, 45.6, 4.0);
        let screen_body = fill(&scr, &m.screen) + &fill("M13.2 9.2H36L22 54.8H13.2Z", &m.glint);
        let pill = format!(
            r#"<path class="{}" d="{}" fill="{}" opacity="0.85"/>"#,
            class::PALE,
            rr(26.5, 51.6, 11.0, 1.8, 0.9),
            self.accent.pale,
        );
        m.defs
            + &ground_shadow("tab", 32.0, 59.0, 19.0, 1.7, 0.18)
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(11.8, 7.8, 40.4, 48.4, 5.4), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
            + &Self::circle_op(32.0, 11.2, 0.9, GLASS_BEZEL, 0.65)
            + &pill
    }

    fn harddisk_body64(&self, prefix: &str, with_led: bool) -> String {
        let m = self.metal_defs(prefix);
        let outer = rr(6.0, 19.0, 52.0, 26.0, 7.0);
        let mut inside = fill(&outer, &m.dark)
            + &fill(&rect(6.0, 29.0, 52.0, 16.0), &m.silver)
            + &Self::stroke_op("M6 28.8H58", gr::INK, 0.32, 0.8)
            + &Self::stroke_op("M6 29.6H58", "#ffffff", 0.50, 0.75)
            + &fill(&rr(12.5, 35.6, 21.0, 2.8, 1.4), gr::DEEP);
        if with_led {
            inside.push_str(&Self::status_led(49.0, 37.0, 1.8, &self.lit));
        }
        m.defs
            + &ground_shadow(prefix, 32.0, 46.2, 24.0, 2.2, 0.18)
            + &Self::clip("c1", &outer, &inside)
            + &inner_top_rim("1", &outer, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &outer, gr::INK, 0.12, 0.32, 0.75, None)
    }

    fn multidisk_unit64(&self, m: &Metal, id: &str, top: f64) -> String {
        let outer = rr(5.0, top, 54.0, 20.0, 5.5);
        let split = top + 8.5;
        let seam = format!("M5 {}H59", f2(split - 0.2));
        let catch = format!("M5 {}H59", f2(split + 0.6));
        let inside = fill(&outer, &m.dark)
            + &fill(&rect(5.0, split, 54.0, 11.5), &m.silver)
            + &Self::stroke_op(&seam, gr::INK, 0.32, 0.8)
            + &Self::stroke_op(&catch, "#ffffff", 0.50, 0.75)
            + &fill(&rr(11.5, split + 4.4, 21.0, 2.6, 1.3), gr::DEEP)
            + &Self::status_led(50.5, split + 5.7, 1.6, &self.lit);
        Self::clip(&format!("c{id}"), &outer, &inside)
            + &inner_top_rim(id, &outer, gr::HI, 0.36, 1.4, None)
            + &subtle_contour_stroke(id, &outer, gr::INK, 0.12, 0.32, 0.75, None)
    }

    fn multidisk64(&self) -> String {
        let m = self.metal_defs("mds");
        let top = self.multidisk_unit64(&m, "1", 10.0);
        let bottom = self.multidisk_unit64(&m, "2", 34.0);
        m.defs + &ground_shadow("mds", 32.0, 55.2, 24.0, 2.0, 0.18) + &top + &bottom
    }

    fn removable_body64(&self, prefix: &str, led_y: f64) -> String {
        let m = self.metal_defs(prefix);
        let plug = rr(24.0, 6.0, 16.0, 12.5, 2.2);
        let body = rr(19.0, 16.5, 26.0, 41.5, 7.2);
        m.defs
            + &ground_shadow(prefix, 32.0, 58.8, 12.0, 1.8, 0.18)
            + &fill(&plug, &m.silver)
            + &inner_top_rim("1", &plug, "#ffffff", 0.50, 1.2, None)
            + &subtle_contour_stroke("1", &plug, gr::DEEP, 0.18, 0.34, 0.7, None)
            + &fill(&rr(27.2, 9.0, 3.2, 3.2, 0.6), gr::INK)
            + &fill(&rr(33.6, 9.0, 3.2, 3.2, 0.6), gr::INK)
            + &fill_with("M24 15.6H40V16.8H24Z", gr::INK, r#" opacity="0.22""#)
            + &fill(&body, &m.dark)
            + &inner_top_rim("2", &body, gr::HI, 0.34, 1.5, None)
            + &subtle_contour_stroke("2", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &Self::status_led(32.0, led_y, 1.8, &self.lit)
    }

    fn drive_optical64(&self) -> String {
        let m = self.metal_defs("opt");
        let outer = rr(5.0, 19.0, 54.0, 26.0, 6.5);
        let inside = fill(&outer, &m.silver)
            + &fill_with(&rect(5.0, 19.0, 54.0, 8.0), gr::HI, r#" opacity="0.35""#)
            + &Self::stroke_op("M5 27H59", gr::INK, 0.20, 0.75)
            + &fill_with(
                &rr(11.0, 35.1, 28.0, 3.4, 1.7),
                "#ffffff",
                r#" opacity="0.45""#,
            )
            + &fill(&rr(11.0, 34.3, 28.0, 3.4, 1.7), gr::INK)
            + &fill("M45.8 36.6L49.5 32.4L53.2 36.6Z", gr::MID_DARK)
            + &fill(&rr(45.8, 38.0, 7.4, 1.8, 0.9), gr::MID_DARK);
        m.defs
            + &ground_shadow("opt", 32.0, 46.2, 24.5, 2.2, 0.18)
            + &Self::clip("c1", &outer, &inside)
            + &inner_top_rim("1", &outer, "#ffffff", 0.55, 1.5, None)
            + &subtle_contour_stroke("1", &outer, gr::DEEP, 0.14, 0.34, 0.75, None)
    }

    fn media_optical64(&self) -> String {
        let m = self.metal_defs("dsc");
        let outer = circ(32.0, 32.0, 26.0);
        let hole = circ(32.0, 32.0, 4.8);
        let disc = format!("{outer}{hole}");
        let hub = format!("{}{hole}", circ(32.0, 32.0, 10.5));
        let wedges = concat!(
            "M39.0 10.2A23.0 23.0 0 0 1 49.4 17.5L41.4 23.5A12.8 12.8 0 0 0 35.8 19.5Z",
            "M25.0 53.8A23.0 23.0 0 0 1 14.6 46.5L22.6 40.5A12.8 12.8 0 0 0 28.2 44.5Z",
        );
        let disc_body = fill_with(&disc, &m.silver, r#" fill-rule="evenodd""#)
            + &fill_with(wedges, "#ffffff", r#" opacity="0.38""#)
            + &Self::circle_stroke(32.0, 32.0, 18.5, gr::DEEP, 0.16, 0.8);
        m.defs
            + &ground_shadow("dsc", 32.0, 58.6, 18.0, 1.8, 0.18)
            + &Self::clip("c1", &outer, &disc_body)
            + &fill_with(&hub, &m.dark, r#" fill-rule="evenodd""#)
            + &Self::circle_stroke(32.0, 32.0, 10.5, gr::INK, 0.28, 0.75)
            + &Self::circle_stroke(32.0, 32.0, 4.8, gr::HI, 0.45, 0.75)
            + &inner_top_rim("1", &outer, "#ffffff", 0.55, 1.5, None)
            + &subtle_contour_stroke("1", &outer, gr::DEEP, 0.14, 0.34, 0.75, None)
    }

    fn media_flash64(&self) -> String {
        let m = self.metal_defs("sd");
        let card = concat!(
            "M16.5 6H38.5C39.6 6 40.6 6.4 41.4 7.2L50.8 16.6",
            "C51.6 17.4 52 18.4 52 19.5V53.5C52 56.2 50.2 58 47.5 58H16.5",
            "C13.8 58 12 56.2 12 53.5V10.5C12 7.8 13.8 6 16.5 6Z",
        );
        let label = rr(17.0, 29.5, 30.0, 23.5, 3.2);
        let mut pins = String::new();
        for x in [17.5, 23.0, 28.5, 34.0] {
            pins.push_str(&fill_with(
                &rr(x - 0.5, 9.6, 4.6, 11.0, 1.2),
                gr::INK,
                r#" opacity="0.45""#,
            ));
            pins.push_str(&fill(&rr(x, 10.2, 3.6, 9.8, 1.0), &m.silver));
        }
        m.defs
            + &ground_shadow("sd", 32.0, 59.0, 17.5, 1.7, 0.18)
            + &fill(card, &m.dark)
            + &inner_top_rim("1", card, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", card, gr::INK, 0.10, 0.30, 0.75, None)
            + &pins
            + &fill(&label, &m.silver)
            + &inner_top_rim("2", &label, "#ffffff", 0.50, 1.2, None)
            + &subtle_contour_stroke("2", &label, gr::INK, 0.10, 0.28, 0.7, None)
            + &fill_with(
                &rr(21.5, 36.5, 21.0, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.55""#,
            )
            + &fill_with(
                &rr(21.5, 42.0, 14.0, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.45""#,
            )
    }

    fn media_floppy64(&self) -> String {
        let m = self.metal_defs("flp");
        let shell = concat!(
            "M10.5 6H49.2C50.1 6 51 6.35 51.7 7.05L56.95 12.3",
            "C57.65 13 58 13.9 58 14.8V53.5C58 56.2 56.2 58 53.5 58H10.5",
            "C7.8 58 6 56.2 6 53.5V10.5C6 7.8 7.8 6 10.5 6Z",
        );
        let shutter = rr(17.5, 6.0, 26.0, 18.0, 2.4);
        let label = rr(13.5, 31.0, 37.0, 27.0, 3.2);
        let inside = fill(shell, &m.dark)
            + &fill(&shutter, &m.silver)
            + &subtle_contour_stroke("2", &shutter, gr::INK, 0.10, 0.30, 0.7, None)
            + &fill(&rr(33.5, 9.8, 5.2, 10.2, 1.2), gr::INK)
            + &fill(&label, &m.silver)
            + &fill(&rr(13.5, 31.0, 37.0, 5.4, 2.0), gr::BASE)
            + &fill_with(
                &rr(19.5, 41.2, 25.0, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.55""#,
            )
            + &fill_with(
                &rr(19.5, 47.0, 17.0, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.45""#,
            );
        m.defs
            + &ground_shadow("flp", 32.0, 59.0, 22.0, 1.8, 0.18)
            + &Self::clip("c1", shell, &inside)
            + &inner_top_rim("1", shell, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", shell, gr::INK, 0.10, 0.30, 0.75, None)
    }

    fn printer64(&self) -> String {
        let m = self.metal_defs("prt");
        let top_sheet = rr(18.0, 6.0, 28.0, 15.0, 2.4);
        let body = rr(6.0, 18.5, 52.0, 25.5, 6.0);
        let out_sheet = rr(16.0, 38.0, 32.0, 20.0, 2.4);
        let inside_body = fill(&body, &m.silver)
            + &Self::stroke_op("M6 29H58", gr::INK, 0.18, 0.75)
            + &fill(&rr(11.5, 34.8, 41.0, 5.6, 2.4), gr::INK)
            + &Self::status_led(49.5, 24.5, 1.7, &self.lit);
        let inside_out = fill(&out_sheet, gr::HI)
            + &fill(&rect(16.0, 38.0, 32.0, 4.2), "url(#g1)")
            + &fill_with(
                &rr(21.0, 45.2, 22.0, 2.2, 1.1),
                gr::BASE,
                r#" opacity="0.65""#,
            )
            + &fill_with(
                &rr(21.0, 50.4, 15.0, 2.2, 1.1),
                gr::BASE,
                r#" opacity="0.5""#,
            );
        m.defs
            + &Self::chin_grad("g1", 0.22)
            + &ground_shadow("prt", 32.0, 58.8, 19.0, 1.8, 0.18)
            + &fill(&top_sheet, gr::HI)
            + &inner_top_rim("1", &top_sheet, "#ffffff", 0.55, 1.2, None)
            + &subtle_contour_stroke("1", &top_sheet, gr::DEEP, 0.14, 0.28, 0.7, None)
            + &Self::clip("c1", &body, &inside_body)
            + &inner_top_rim("2", &body, "#ffffff", 0.55, 1.5, None)
            + &subtle_contour_stroke("2", &body, gr::DEEP, 0.12, 0.32, 0.75, None)
            + &Self::clip("c2", &out_sheet, &inside_out)
            + &subtle_contour_stroke("3", &out_sheet, gr::DEEP, 0.14, 0.30, 0.7, None)
    }

    fn scanner64(&self) -> String {
        let m = self.metal_defs("scn");
        let base = rr(5.0, 24.5, 54.0, 23.5, 6.0);
        let lid = rr(5.0, 16.0, 54.0, 9.5, 4.5);
        let glow = format!(
            r#"<path class="{}" d="{}" fill="{}" opacity="0.24"/>"#,
            class::LIGHT,
            rr(10.0, 27.5, 44.0, 3.8, 1.9),
            self.accent.light,
        );
        m.defs
            + &ground_shadow("scn", 32.0, 49.2, 24.5, 2.1, 0.18)
            + &fill(&base, &m.silver)
            + &inner_top_rim("1", &base, "#ffffff", 0.50, 1.4, None)
            + &subtle_contour_stroke("1", &base, gr::DEEP, 0.12, 0.32, 0.75, None)
            + &fill(&rr(9.0, 26.8, 46.0, 5.2, 2.4), gr::INK)
            + &glow
            + &fill(&rr(11.0, 28.1, 42.0, 2.6, 1.3), &m.screen)
            + &fill(&rr(11.5, 39.2, 16.0, 2.6, 1.3), gr::DEEP)
            + &Self::status_led(50.5, 40.5, 1.7, &self.lit)
            + &fill(&lid, &m.dark)
            + &inner_top_rim("2", &lid, gr::HI, 0.36, 1.4, None)
            + &subtle_contour_stroke("2", &lid, gr::INK, 0.10, 0.30, 0.75, None)
    }

    fn keyboard64(&self) -> String {
        let m = self.metal_defs("kbd");
        let chassis = rr(5.0, 17.0, 54.0, 30.0, 6.2);
        let mut keys = String::new();
        for row in 0..3 {
            let y = 20.8 + f64::from(row) * 6.0;
            for col in 0..8 {
                let x = 9.1 + f64::from(col) * 5.9;
                let shadow_d = rr(x, y + 0.6, 4.5, 4.4, 1.2);
                let cap_d = rr(x, y, 4.5, 4.4, 1.2);
                if row == 1 && col == 7 {
                    let _ = write!(
                        keys,
                        r#"<path class="{}" d="{shadow_d}" fill="{}" opacity="0.45"/>"#,
                        class::DEEP,
                        self.accent.deep,
                    );
                    keys.push_str(&fill_class(&cap_d, &self.accent.base, class::BASE));
                } else {
                    keys.push_str(&fill_with(&shadow_d, gr::INK, r#" opacity="0.45""#));
                    keys.push_str(&fill(&cap_d, gr::HI));
                }
            }
        }
        m.defs
            + &ground_shadow("kbd", 32.0, 48.5, 25.0, 2.0, 0.18)
            + &fill(&chassis, &m.dark)
            + &inner_top_rim("1", &chassis, gr::HI, 0.34, 1.5, None)
            + &subtle_contour_stroke("1", &chassis, gr::INK, 0.10, 0.30, 0.75, None)
            + &keys
            + &fill_with(
                &rr(20.5, 39.8, 23.0, 3.8, 1.3),
                gr::INK,
                r#" opacity="0.45""#,
            )
            + &fill(&rr(20.5, 39.2, 23.0, 3.8, 1.3), gr::HI)
    }

    fn mouse64(&self) -> String {
        let m = self.metal_defs("mse");
        let body = rr(18.5, 6.0, 27.0, 52.0, 13.5);
        let inside = fill(&body, &m.dark)
            + &Self::stroke_op("M32 6V24.5M18.5 24.5H45.5", gr::INK, 0.45, 1.2)
            + &Self::stroke_op("M18.5 25.4H45.5", "#ffffff", 0.16, 0.7)
            + &fill(&rr(29.0, 10.2, 6.0, 11.2, 3.0), gr::INK)
            + &fill(&rr(30.0, 11.2, 4.0, 9.2, 2.0), &m.silver)
            + &Self::stroke_op(
                "M30.6 14.2H33.4M30.6 15.8H33.4M30.6 17.4H33.4",
                gr::DEEP,
                0.55,
                0.7,
            );
        m.defs
            + &ground_shadow("mse", 32.0, 59.0, 12.5, 1.7, 0.18)
            + &Self::clip("c1", &body, &inside)
            + &inner_top_rim("1", &body, gr::HI, 0.38, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.10, 0.30, 0.75, None)
    }

    fn gaming64(&self) -> String {
        let m = self.metal_defs("gam");
        let left_bumper = "M12.2 20.0C13.0 14.2 15.6 12.4 19.2 12.4H22.0C23.2 12.4 24.0 13.2 24.0 14.4V20.0H12.2Z";
        let right_bumper = "M51.8 20.0C51.0 14.2 48.4 12.4 44.8 12.4H42.0C40.8 12.4 40.0 13.2 40.0 14.4V20.0H51.8Z";
        let body = concat!(
            "M32 15.0C38.5 15.0 42.8 15.2 46.8 16.2",
            "C50.8 17.2 53.8 21.0 55.2 26.5",
            "C56.6 32.0 58.7 37.0 58.2 41.5",
            "C57.7 46.0 55.0 51.2 51.0 51.2",
            "C47.4 51.2 45.4 47.8 43.6 44.6",
            "C42.1 42.0 39.2 41.4 32.0 41.4",
            "C24.8 41.4 21.9 42.0 20.4 44.6",
            "C18.6 47.8 16.6 51.2 13.0 51.2",
            "C9.0 51.2 6.3 46.0 5.8 41.5",
            "C5.3 37.0 7.4 32.0 8.8 26.5",
            "C10.2 21.0 13.2 17.2 17.2 16.2",
            "C21.2 15.2 25.5 15.0 32.0 15.0Z",
        );
        let dpad = concat!(
            "M17.2 23.0H18.8Q19.6 23.0 19.6 23.8V26.0H21.8Q22.6 26.0 22.6 26.8V28.4",
            "Q22.6 29.2 21.8 29.2H19.6V31.4Q19.6 32.2 18.8 32.2H17.2",
            "Q16.4 32.2 16.4 31.4V29.2H14.2Q13.4 29.2 13.4 28.4V26.8",
            "Q13.4 26.0 14.2 26.0H16.4V23.8Q16.4 23.0 17.2 23.0Z",
        );
        let mut sticks = String::new();
        for cx in [25.5, 38.5] {
            sticks.push_str(&Self::circle_op(cx, 35.5, 4.2, gr::INK, 0.62));
            sticks.push_str(&Self::circle_stroke(cx, 35.5, 4.2, gr::HI, 0.14, 0.6));
            sticks.push_str(&Self::circle_op(cx, 36.0, 3.0, gr::INK, 0.45));
            sticks.push_str(&Self::circle(cx, 35.5, 2.9, &m.dark));
            sticks.push_str(&Self::circle_stroke(cx, 35.5, 2.2, gr::HI, 0.24, 0.65));
            sticks.push_str(&Self::circle(cx, 35.5, 1.7, gr::DEEP));
        }
        let mut buttons = String::new();
        for (bx, by, tint) in [
            (46.0, 23.6, self.amber.light.as_str()),
            (50.0, 27.6, self.recording.as_str()),
            (46.0, 31.6, self.lit.as_str()),
            (42.0, 27.6, self.blue.light.as_str()),
        ] {
            buttons.push_str(&Self::circle_op(bx, by + 0.45, 2.05, gr::INK, 0.45));
            buttons.push_str(&Self::circle(bx, by, 1.85, tint));
            buttons.push_str(&Self::circle_op(bx - 0.5, by - 0.5, 0.45, "#ffffff", 0.45));
        }
        m.defs
            + &ground_shadow("gam", 32.0, 52.8, 22.5, 1.9, 0.18)
            + &fill(left_bumper, &m.silver)
            + &subtle_contour_stroke("3", left_bumper, gr::DEEP, 0.14, 0.32, 0.7, None)
            + &fill(right_bumper, &m.silver)
            + &subtle_contour_stroke("4", right_bumper, gr::DEEP, 0.14, 0.32, 0.7, None)
            + &fill(body, &m.dark)
            + &inner_top_rim("1", body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", body, gr::INK, 0.10, 0.30, 0.75, None)
            + &Self::circle_op(18.0, 27.6, 6.2, gr::INK, 0.36)
            + &fill(dpad, &m.silver)
            + &inner_top_rim("2", dpad, "#ffffff", 0.45, 0.85, None)
            + &Self::circle_op(18.0, 27.6, 1.1, gr::DEEP, 0.45)
            + &sticks
            + &fill(&rr(25.8, 22.0, 2.6, 1.3, 0.65), gr::BASE)
            + &fill(&rr(35.6, 22.0, 2.6, 1.3, 0.65), gr::BASE)
            + &Self::status_led(32.0, 24.4, 1.35, &self.lit)
            + &buttons
    }

    fn input_tablet64(&self) -> String {
        let m = self.metal_defs("ptb");
        let body = rr(5.0, 13.0, 54.0, 38.0, 6.2);
        let mut keys = String::new();
        for y in [19.5, 25.0, 35.0, 40.5] {
            keys.push_str(&fill(&rr(7.8, y, 3.0, 4.0, 1.1), gr::INK));
        }
        keys.push_str(&fill(&rr(7.8, 30.2, 3.0, 3.6, 1.5), gr::LIGHT));
        let pen_shape = "M37.8 15.5A2.2 2.2 0 0 1 42.2 15.5V40.5L40 46L37.8 40.5Z";
        let stylus = format!(
            r#"<g transform="rotate(38 40 31)">{}</g>"#,
            fill_with(
                pen_shape,
                gr::INK,
                r#" opacity="0.32" transform="translate(1.2 1.2)""#,
            ) + &fill(pen_shape, &m.silver)
                + &fill(&rect(37.8, 28.0, 4.4, 9.5), &m.dark)
                + &fill("M38.7 42.2H41.3L40 46Z", gr::INK)
                + &subtle_contour_stroke("2", pen_shape, gr::INK, 0.14, 0.30, 0.65, None),
        );
        m.defs
            + &ground_shadow("ptb", 32.0, 52.2, 24.5, 2.0, 0.18)
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &keys
            + &fill(&rr(13.5, 17.5, 41.5, 29.0, 3.2), gr::INK)
            + &fill_with(
                &rr(14.5, 18.5, 39.5, 27.0, 2.4),
                gr::MID_DARK,
                r#" opacity="0.65""#,
            )
            + &stylus
    }

    fn ebook64(&self) -> String {
        let m = self.metal_defs("ebk");
        let body = rr(12.0, 6.0, 40.0, 52.0, 6.5);
        let mut lines = String::new();
        for (y, w) in [
            (16.0, 24.0),
            (21.2, 24.0),
            (26.4, 24.0),
            (31.6, 24.0),
            (36.8, 15.0),
        ] {
            lines.push_str(&fill_with(
                &rr(20.0, y, w, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.62""#,
            ));
        }
        m.defs
            + &ground_shadow("ebk", 32.0, 59.0, 17.5, 1.7, 0.18)
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(15.2, 9.5, 33.6, 39.2, 3.0), gr::INK)
            + &fill(&rr(16.2, 10.5, 31.6, 37.2, 2.2), &m.silver)
            + &lines
            + &fill(&rr(27.0, 52.4, 10.0, 2.2, 1.1), gr::BASE)
    }

    fn multimedia_player64(&self) -> String {
        let m = self.metal_defs("mmp");
        let body = rr(15.0, 6.0, 34.0, 52.0, 7.2);
        let scr = rr(19.6, 10.9, 24.8, 17.4, 2.4);
        let wheel = circ(32.0, 43.2, 9.4);
        let screen_body = fill(&scr, &m.screen) + &fill("M19.6 10.9H34L25 28.3H19.6Z", &m.glint);
        m.defs
            + &ground_shadow("mmp", 32.0, 59.0, 15.0, 1.7, 0.18)
            + &fill(&body, &m.silver)
            + &inner_top_rim("1", &body, "#ffffff", 0.55, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::DEEP, 0.14, 0.34, 0.75, None)
            + &fill(&rr(18.5, 9.8, 27.0, 19.6, 3.4), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
            + &Self::circle_op(32.0, 43.2, 10.0, gr::INK, 0.24)
            + &fill(&wheel, &m.dark)
            + &inner_top_rim("2", &wheel, gr::HI, 0.30, 1.1, None)
            + &Self::circle(32.0, 43.2, 3.8, &m.silver)
            + &Self::circle_stroke(32.0, 43.2, 3.8, gr::INK, 0.25, 0.6)
    }

    fn headphones64(&self) -> String {
        let m = self.metal_defs("hp");
        let left_cup = rr(6.5, 33.5, 9.5, 22.0, 4.75);
        let right_cup = rr(48.0, 33.5, 9.5, 22.0, 4.75);
        m.defs
            + &ground_shadow("hp", 32.0, 57.2, 19.0, 2.0, 0.18)
            + &line(
                "M10.5 37.5V31C10.5 19.2 19.8 10.5 32 10.5C44.2 10.5 53.5 19.2 53.5 31V37.5",
                &m.dark,
                5.2,
                "round",
            )
            + &Self::stroke_cap(
                "M16.8 17.4C20.7 13.3 26.1 10.9 32 10.9C37.9 10.9 43.3 13.3 47.2 17.4",
                gr::HI,
                0.34,
                1.2,
            )
            + &fill(&rr(12.2, 35.0, 6.5, 19.0, 3.2), gr::INK)
            + &fill(&rr(45.3, 35.0, 6.5, 19.0, 3.2), gr::INK)
            + &fill(&left_cup, &m.silver)
            + &fill(&right_cup, &m.silver)
            + &inner_top_rim("1", &left_cup, "#ffffff", 0.55, 1.4, None)
            + &inner_top_rim("2", &right_cup, "#ffffff", 0.55, 1.4, None)
            + &subtle_contour_stroke("1", &left_cup, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &subtle_contour_stroke("2", &right_cup, gr::DEEP, 0.14, 0.34, 0.7, None)
    }

    fn headset64(&self) -> String {
        let m = self.metal_defs("hst");
        let left_cup = rr(6.5, 30.5, 9.5, 21.5, 4.75);
        let right_cup = rr(48.0, 30.5, 9.5, 21.5, 4.75);
        let mic = rr(25.5, 52.8, 7.6, 5.2, 2.6);
        m.defs
            + &ground_shadow("hst", 32.0, 58.8, 19.0, 1.7, 0.18)
            + &line(
                "M10.5 34.5V28.5C10.5 17.5 19.8 9.2 32 9.2C44.2 9.2 53.5 17.5 53.5 28.5V34.5",
                &m.dark,
                5.2,
                "round",
            )
            + &Self::stroke_cap(
                "M16.8 15.8C20.7 11.9 26.1 9.6 32 9.6C37.9 9.6 43.3 11.9 47.2 15.8",
                gr::HI,
                0.34,
                1.2,
            )
            + &fill(&rr(12.2, 32.0, 6.5, 18.5, 3.2), gr::INK)
            + &fill(&rr(45.3, 32.0, 6.5, 18.5, 3.2), gr::INK)
            + &line(
                "M11.5 51C11.5 54.4 14.8 55.4 19.5 55.4H27.5",
                &m.dark,
                3.0,
                "round",
            )
            + &fill(&left_cup, &m.silver)
            + &fill(&right_cup, &m.silver)
            + &inner_top_rim("1", &left_cup, "#ffffff", 0.55, 1.4, None)
            + &inner_top_rim("2", &right_cup, "#ffffff", 0.55, 1.4, None)
            + &subtle_contour_stroke("1", &left_cup, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &subtle_contour_stroke("2", &right_cup, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &fill(&mic, &m.dark)
            + &inner_top_rim("3", &mic, gr::HI, 0.36, 1.1, None)
            + &subtle_contour_stroke("3", &mic, gr::INK, 0.12, 0.30, 0.7, None)
    }

    fn speakers64(&self) -> String {
        let m = self.metal_defs("spk");
        let cabinet = rr(14.0, 6.0, 36.0, 52.0, 7.2);
        m.defs
            + &ground_shadow("spk", 32.0, 59.0, 16.5, 1.8, 0.18)
            + &fill(&cabinet, &m.dark)
            + &inner_top_rim("1", &cabinet, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &cabinet, gr::INK, 0.10, 0.30, 0.75, None)
            + &Self::circle(32.0, 18.2, 6.2, gr::INK)
            + &Self::circle_op(32.0, 18.2, 4.2, &m.silver, 0.85)
            + &Self::circle(32.0, 18.2, 2.1, gr::INK)
            + &Self::circle(32.0, 40.8, 12.2, gr::INK)
            + &Self::circle_op(32.0, 40.8, 9.6, &m.silver, 0.90)
            + &Self::circle(32.0, 40.8, 6.6, gr::DEEP)
            + &Self::circle(32.0, 40.8, 3.2, gr::INK)
    }

    fn microphone64(&self) -> String {
        let m = self.metal_defs("mic");
        let foot = rr(21.0, 53.0, 22.0, 5.0, 2.5);
        let capsule = rr(23.2, 6.0, 17.6, 29.8, 8.8);
        let mut slots = String::new();
        for y in [11.2, 15.2, 19.2] {
            slots.push_str(&fill_with(
                &rr(27.5, y, 9.0, 2.0, 1.0),
                gr::DEEP,
                r#" opacity="0.72""#,
            ));
        }
        let inside = fill(&rect(23.2, 6.0, 17.6, 18.2), &m.silver)
            + &fill(&rect(23.2, 24.2, 17.6, 11.6), &m.dark)
            + &Self::stroke_op("M23.2 24.2H40.8", gr::INK, 0.35, 0.8)
            + &slots;
        m.defs
            + &ground_shadow("mic", 32.0, 58.8, 13.5, 1.7, 0.18)
            + &line(
                "M18.5 27.5A13.5 13.5 0 0 0 45.5 27.5M32 41V53.5",
                &m.dark,
                3.6,
                "round",
            )
            + &fill(&foot, &m.silver)
            + &inner_top_rim("1", &foot, "#ffffff", 0.55, 1.2, None)
            + &subtle_contour_stroke("1", &foot, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &Self::clip("c1", &capsule, &inside)
            + &inner_top_rim("2", &capsule, "#ffffff", 0.50, 1.4, None)
            + &subtle_contour_stroke("2", &capsule, gr::INK, 0.12, 0.32, 0.75, None)
    }

    fn camera_photo64(&self) -> String {
        let m = self.metal_defs("cam");
        let body = rr(5.0, 16.0, 54.0, 37.0, 7.5);
        let prism = "M21.8 16.6L24.1 11.8C24.5 10.9 25.4 10.4 26.4 10.4H37.6C38.6 10.4 39.5 10.9 39.9 11.8L42.2 16.6Z";
        let top_deck_grad = format!(
            concat!(
                "<defs>",
                r#"<linearGradient id="ctd" gradientUnits="userSpaceOnUse" x1="0" y1="10.4" x2="0" y2="24.5">"#,
                r#"<stop offset="0%" stop-color="{hi}"/><stop offset="55%" stop-color="{page}"/><stop offset="100%" stop-color="{light}"/>"#,
                "</linearGradient>",
                "</defs>",
            ),
            hi = gr::HI,
            page = gr::PAGE,
            light = gr::LIGHT,
        );
        let inside = fill(&body, &m.dark)
            + &fill(&rect(5.0, 16.0, 54.0, 8.5), "url(#ctd)")
            + &Self::stroke_op("M5 24.5H59", gr::INK, 0.32, 0.8);
        let lens = LensSpec {
            cx: 32.0,
            cy: 36.0,
            ring: 12.8,
            barrel: 10.2,
            glass: 7.8,
            pupil: 3.5,
            glint_off: 2.7,
            glint_r: 1.7,
        };
        m.defs
            + &top_deck_grad
            + &self.lens_grad("cln")
            + &ground_shadow("cam", 32.0, 54.2, 24.0, 2.1, 0.18)
            + &fill(&rr(11.5, 13.0, 6.5, 3.5, 1.2), "url(#ctd)")
            + &Self::clip("c1", &body, &inside)
            + &inner_top_rim("1", &body, "#ffffff", 0.48, 1.4, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.12, 0.30, 0.75, None)
            + &fill(prism, "url(#ctd)")
            + &inner_top_rim("2", prism, "#ffffff", 0.56, 1.3, None)
            + &fill(&rr(46.5, 18.6, 6.8, 3.4, 1.3), gr::MID_DARK)
            + &Self::coated_lens(&lens, &m.silver, "cln")
    }

    fn camera_video64(&self) -> String {
        let m = self.metal_defs("cvd");
        let body = rr(5.0, 18.0, 39.0, 28.0, 6.5);
        let cone = "M43.5 26.2L56.6 19.8C57.8 19.2 59 20.1 59 21.4V42.6C59 43.9 57.8 44.8 56.6 44.2L43.5 37.8Z";
        m.defs
            + &ground_shadow("cvd", 32.0, 47.4, 23.0, 2.0, 0.18)
            + &fill(cone, &m.silver)
            + &inner_top_rim("1", cone, "#ffffff", 0.50, 1.3, None)
            + &subtle_contour_stroke("1", cone, gr::DEEP, 0.12, 0.32, 0.75, None)
            + &fill_with(&rect(43.2, 25.5, 1.6, 13.0), gr::INK, r#" opacity="0.25""#)
            + &fill(&body, &m.dark)
            + &inner_top_rim("2", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("2", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill_with(
                &rr(11.5, 29.8, 22.0, 10.2, 2.4),
                gr::INK,
                r#" opacity="0.65""#,
            )
            + &Self::status_led(13.5, 24.5, 1.8, &self.recording)
    }

    fn camera_web64(&self) -> String {
        let m = self.metal_defs("web");
        let foot = rr(16.0, 51.0, 32.0, 7.0, 3.5);
        let head = circ(32.0, 26.0, 20.0);
        let lens = LensSpec {
            cx: 32.0,
            cy: 26.0,
            ring: 10.2,
            barrel: 8.0,
            glass: 6.0,
            pupil: 2.6,
            glint_off: 2.2,
            glint_r: 1.4,
        };
        m.defs
            + &Self::chin_grad("g1", 0.26)
            + &self.lens_grad("wln")
            + &ground_shadow("web", 32.0, 58.8, 17.5, 1.7, 0.18)
            + &fill(&foot, &m.silver)
            + &inner_top_rim("1", &foot, "#ffffff", 0.55, 1.3, None)
            + &subtle_contour_stroke("1", &foot, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &fill("M27.8 42.5H36.2L37.4 51.5H26.6Z", &m.silver)
            + &fill("M27.8 43H36.2L36.8 47H27.2Z", "url(#g1)")
            + &fill(&head, &m.dark)
            + &inner_top_rim("2", &head, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("2", &head, gr::INK, 0.10, 0.32, 0.75, None)
            + &Self::coated_lens(&lens, &m.silver, "wln")
            + &Self::status_led(32.0, 11.2, 1.4, &self.lit)
    }

    fn modem64(&self) -> String {
        let m = self.metal_defs("mdm");
        let body = rr(5.0, 32.5, 54.0, 19.5, 6.2);
        let inside = fill(&body, &m.dark)
            + &fill(&rect(5.0, 38.0, 54.0, 14.0), &m.silver)
            + &Self::stroke_op("M5 37.8H59", gr::INK, 0.30, 0.8)
            + &Self::stroke_op("M5 38.6H59", "#ffffff", 0.48, 0.75)
            + &fill(&rr(11.0, 42.0, 21.0, 6.0, 3.0), gr::INK)
            + &Self::status_led(14.8, 45.0, 1.5, &self.lit)
            + &Self::status_led(21.5, 45.0, 1.5, &self.lit)
            + &Self::status_led(28.2, 45.0, 1.5, &self.lit)
            + &fill(&rr(37.5, 43.7, 15.0, 2.6, 1.3), gr::DEEP);
        m.defs
            + &ground_shadow("mdm", 32.0, 53.0, 24.5, 2.1, 0.18)
            + &line(
                "M17.5 34.5L13.8 14M46.5 34.5L50.2 14",
                &m.dark,
                3.6,
                "round",
            )
            + &fill(&rr(15.2, 30.8, 4.6, 3.5, 1.2), gr::INK)
            + &fill(&rr(44.2, 30.8, 4.6, 3.5, 1.2), gr::INK)
            + &Self::clip("c1", &body, &inside)
            + &inner_top_rim("1", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &body, gr::INK, 0.12, 0.32, 0.75, None)
    }

    fn server64(&self) -> String {
        let m = self.metal_defs("srv");
        let tower = rr(13.5, 6.0, 37.0, 52.0, 6.5);
        let mut sleds = String::new();
        for y in [11.0, 21.6, 32.2] {
            sleds.push_str(&fill(&rr(18.0, y, 28.0, 8.0, 2.4), gr::INK));
            sleds.push_str(&fill_with(
                &rr(21.0, y + 3.2, 12.0, 1.6, 0.8),
                gr::LIGHT,
                r#" opacity="0.55""#,
            ));
            sleds.push_str(&Self::status_led(41.5, y + 4.0, 1.5, &self.lit));
        }
        m.defs
            + &ground_shadow("srv", 32.0, 58.8, 17.0, 1.8, 0.18)
            + &fill(&tower, &m.dark)
            + &inner_top_rim("1", &tower, gr::HI, 0.34, 1.5, None)
            + &subtle_contour_stroke("1", &tower, gr::INK, 0.10, 0.30, 0.75, None)
            + &sleds
            + &fill_with(
                &rr(20.0, 45.4, 24.0, 2.2, 1.1),
                gr::INK,
                r#" opacity="0.85""#,
            )
            + &fill_with(
                &rr(20.0, 50.4, 24.0, 2.2, 1.1),
                gr::INK,
                r#" opacity="0.85""#,
            )
    }

    fn mini_display64(m: &Metal, id: &str, cx: f64, top_y: f64) -> String {
        let x = cx - 11.0;
        let bezel = rr(x, top_y, 22.0, 15.0, 2.4);
        let foot = rr(cx - 5.0, top_y + 16.0, 10.0, 2.0, 1.0);
        let scr = rr(x + 2.0, top_y + 2.0, 18.0, 11.0, 1.2);
        let glint = format!(
            "M{} {}H{}L{} {}H{}Z",
            f2(x + 2.0),
            f2(top_y + 2.0),
            f2(x + 12.5),
            f2(x + 7.5),
            f2(top_y + 13.0),
            f2(x + 2.0),
        );
        let neck = format!(
            "M{} {}H{}L{} {}H{}Z",
            f2(cx - 2.0),
            f2(top_y + 14.5),
            f2(cx + 2.0),
            f2(cx + 2.6),
            f2(top_y + 16.4),
            f2(cx - 2.6),
        );
        let scr_body =
            fill(&rect(x + 2.0, top_y + 2.0, 18.0, 11.0), &m.screen) + &fill(&glint, &m.glint);
        fill(&foot, &m.silver)
            + &fill(&neck, &m.silver)
            + &fill(&bezel, &m.dark)
            + &inner_top_rim(id, &bezel, gr::HI, 0.34, 1.1, None)
            + &subtle_contour_stroke(id, &bezel, gr::INK, 0.10, 0.30, 0.7, None)
            + &fill(&rr(x + 1.0, top_y + 1.0, 20.0, 13.0, 1.8), GLASS_BEZEL)
            + &Self::clip(&format!("c{id}"), &scr, &scr_body)
    }

    fn workgroup64(&self) -> String {
        let m = self.metal_defs("wgp");
        let top = Self::mini_display64(&m, "1", 32.0, 7.0);
        let left = Self::mini_display64(&m, "2", 17.0, 39.0);
        let right = Self::mini_display64(&m, "3", 47.0, 39.0);
        m.defs
            + &ground_shadow("wgp", 32.0, 58.2, 23.0, 1.8, 0.16)
            + &line("M32 24.5V31.5M17 39.5V31.5H47V39.5", gr::DEEP, 2.6, "round")
            + &Self::circle(32.0, 31.5, 2.4, &m.silver)
            + &Self::circle_stroke(32.0, 31.5, 2.4, gr::INK, 0.30, 0.7)
            + &top
            + &left
            + &right
    }

    fn battery64(&self) -> String {
        let m = self.metal_defs("bat");
        let cap = rr(25.0, 6.0, 14.0, 6.0, 2.2);
        let body = rr(17.0, 11.5, 30.0, 46.5, 6.2);
        let charge = rr(22.5, 24.5, 19.0, 21.5, 2.2);
        let charge_body = fill(&rect(22.5, 24.5, 19.0, 21.5), &m.screen)
            + &fill("M22.5 24.5H34L27.5 46H22.5Z", &m.glint);
        m.defs
            + &ground_shadow("bat", 32.0, 58.8, 14.0, 1.7, 0.18)
            + &fill(&cap, &m.silver)
            + &inner_top_rim("1", &cap, "#ffffff", 0.55, 1.2, None)
            + &subtle_contour_stroke("1", &cap, gr::DEEP, 0.16, 0.34, 0.7, None)
            + &fill_with(&rect(25.0, 10.6, 14.0, 1.6), gr::INK, r#" opacity="0.24""#)
            + &fill(&body, &m.dark)
            + &inner_top_rim("2", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("2", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(21.0, 16.5, 22.0, 31.0, 3.4), gr::INK)
            + &Self::clip("c1", &charge, &charge_body)
            + &inner_top_rim(
                "3",
                &charge,
                &self.accent.pale,
                0.35,
                1.1,
                Some(class::PALE),
            )
            + &Self::status_led(32.0, 52.8, 1.7, &self.lit)
    }

    fn ups64(&self) -> String {
        let m = self.metal_defs("ups");
        let tower = rr(13.5, 6.0, 37.0, 52.0, 6.5);
        let mut outlets = String::new();
        for (idx, y) in [(2, 29.0), (3, 42.0)] {
            let socket = rr(20.5, y, 23.0, 10.2, 3.2);
            let id = idx.to_string();
            outlets.push_str(&fill(&socket, &m.silver));
            outlets.push_str(&subtle_contour_stroke(
                &id,
                &socket,
                gr::INK,
                0.14,
                0.30,
                0.7,
                None,
            ));
            outlets.push_str(&fill(&rr(25.2, y + 2.5, 2.4, 5.2, 1.1), gr::INK));
            outlets.push_str(&fill(&rr(36.4, y + 2.5, 2.4, 5.2, 1.1), gr::INK));
            outlets.push_str(&Self::circle(32.0, y + 6.4, 1.4, gr::INK));
        }
        m.defs
            + &ground_shadow("ups", 32.0, 58.8, 17.0, 1.8, 0.18)
            + &fill(&tower, &m.dark)
            + &inner_top_rim("1", &tower, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &tower, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(18.0, 11.0, 28.0, 11.0, 2.8), gr::INK)
            + &fill(&rr(20.5, 14.7, 16.0, 3.6, 1.8), &m.screen)
            + &Self::status_led(41.8, 16.5, 1.5, &self.lit)
            + &Self::stroke_op("M18 25.5H46", gr::INK, 0.35, 0.8)
            + &Self::stroke_op("M18 26.3H46", "#ffffff", 0.12, 0.7)
            + &outlets
    }

    fn cpu64(&self) -> String {
        let m = self.metal_defs("cpu");
        let substrate = rr(10.5, 10.5, 43.0, 43.0, 5.5);
        let ihs = rr(16.5, 16.5, 31.0, 31.0, 3.8);
        let mut pins = String::new();
        for pos in [17.8, 24.2, 30.6, 37.0, 43.4] {
            pins.push_str(&fill(&rr(pos, 6.0, 2.8, 6.5, 1.1), "url(#gold)"));
            pins.push_str(&fill(&rr(pos, 51.5, 2.8, 6.5, 1.1), "url(#gold)"));
            pins.push_str(&fill(&rr(6.0, pos, 6.5, 2.8, 1.1), "url(#gold)"));
            pins.push_str(&fill(&rr(51.5, pos, 6.5, 2.8, 1.1), "url(#gold)"));
        }
        m.defs
            + &Self::tone_grad("gold", &self.amber)
            + &ground_shadow("cpu", 32.0, 58.6, 22.5, 1.8, 0.18)
            + &pins
            + &fill(&substrate, &m.dark)
            + &inner_top_rim("1", &substrate, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &substrate, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill_with(
                &rr(15.2, 15.2, 33.6, 33.6, 4.4),
                gr::INK,
                r#" opacity="0.65""#,
            )
            + &fill(&ihs, &m.silver)
            + &inner_top_rim("2", &ihs, "#ffffff", 0.58, 1.4, None)
            + &subtle_contour_stroke("2", &ihs, gr::DEEP, 0.14, 0.34, 0.75, None)
            + &fill_with(
                &rr(23.5, 28.8, 17.0, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.45""#,
            )
            + &fill_with(
                &rr(23.5, 33.2, 11.0, 2.2, 1.1),
                gr::DEEP,
                r#" opacity="0.38""#,
            )
            + &fill("M13.2 50.2L17.2 50.2L13.2 46.2Z", &self.amber.light)
    }

    fn memory64(&self) -> String {
        let m = self.metal_defs("mem");
        let pcb = concat!(
            "M9.2 16H54.8C57.2 16 59 17.8 59 20.2V43.8C59 45.9 57.5 47.5 55.4 47.5",
            "H39.4C38.6 47.5 38.2 47 38.2 46.2V44.2C38.2 43.1 37.4 42.4 36.4 42.4",
            "H35.6C34.6 42.4 33.8 43.1 33.8 44.2V46.2C33.8 47 33.4 47.5 32.6 47.5",
            "H8.6C6.5 47.5 5 45.9 5 43.8V20.2C5 17.8 6.8 16 9.2 16Z",
        );
        let mut inside = fill(pcb, &m.dark);
        for x in [8.6, 21.0, 33.4, 45.8] {
            inside.push_str(&fill(&rr(x, 21.2, 9.6, 16.0, 2.0), gr::INK));
            inside.push_str(&fill_with(
                &rr(x + 1.2, 22.4, 7.2, 1.4, 0.7),
                gr::HI,
                r#" opacity="0.16""#,
            ));
            inside.push_str(&Self::circle_op(x + 2.4, 34.8, 0.85, gr::LIGHT, 0.45));
        }
        for x in [9.0, 13.0, 17.0, 21.0, 25.0, 29.0, 40.6, 44.6, 48.6, 52.6] {
            inside.push_str(&fill(&rr(x, 41.8, 2.4, 6.2, 0.7), "url(#gold)"));
        }
        m.defs
            + &Self::tone_grad("gold", &self.amber)
            + &ground_shadow("mem", 32.0, 49.5, 24.5, 2.0, 0.18)
            + &Self::clip("c1", pcb, &inside)
            + &inner_top_rim("1", pcb, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", pcb, gr::INK, 0.10, 0.32, 0.75, None)
    }

    fn audio_card64(&self) -> String {
        let (silver, base) = self.pcie_card_base64("aud", false);
        let dac_cap = rr(20.5, 24.2, 12.0, 12.0, 1.8);
        let mut jacks = String::new();
        for (cy, color) in [
            (21.5, self.lit.as_str()),
            (30.2, self.recording.as_str()),
            (38.9, self.blue.base.as_str()),
        ] {
            jacks.push_str(&Self::circle_op(47.5, cy, 3.9, gr::INK, 0.55));
            jacks.push_str(&Self::circle(47.5, cy, 3.3, color));
            jacks.push_str(&Self::circle(47.5, cy, 1.6, gr::INK));
            jacks.push_str(&Self::circle_stroke(47.5, cy, 3.1, "#ffffff", 0.28, 0.6));
        }
        base + &fill(&rr(17.5, 21.2, 18.0, 18.0, 2.8), gr::INK)
            + &fill(&dac_cap, &silver)
            + &inner_top_rim("3", &dac_cap, "#ffffff", 0.50, 1.0, None)
            + &fill_with(
                &rr(23.0, 29.2, 7.0, 1.8, 0.9),
                gr::DEEP,
                r#" opacity="0.50""#,
            )
            + &jacks
    }

    fn touchpad64(&self) -> String {
        let m = self.metal_defs("tpd");
        let frame = rr(6.0, 6.0, 52.0, 52.0, 8.0);
        let pad = rr(9.5, 9.5, 45.0, 45.0, 5.2);
        let pad_body = fill(&rect(9.5, 9.5, 45.0, 45.0), &m.dark)
            + &fill("M9.5 9.5H36L20 54.5H9.5Z", &m.glint)
            + &Self::stroke_op("M9.5 43.2H54.5M32 43.2V54.5", gr::INK, 0.45, 1.1)
            + &Self::stroke_op("M9.5 44.1H54.5", "#ffffff", 0.14, 0.7)
            + &Self::stroke_op("M32.9 43.8V54.5", "#ffffff", 0.12, 0.7);
        m.defs
            + &ground_shadow("tpd", 32.0, 59.0, 23.0, 1.8, 0.18)
            + &fill(&frame, &m.silver)
            + &inner_top_rim("1", &frame, "#ffffff", 0.62, 1.5, None)
            + &subtle_contour_stroke("1", &frame, gr::DEEP, 0.14, 0.34, 0.75, None)
            + &Self::clip("c1", &pad, &pad_body)
            + &subtle_contour_stroke("2", &pad, gr::INK, 0.38, 0.14, 0.8, None)
    }

    fn dialpad64(&self) -> String {
        let m = self.metal_defs("dlp");
        let chassis = rr(12.0, 6.0, 40.0, 52.0, 7.2);
        let mut keys = String::new();
        for row in 0..4 {
            let y = 11.5 + f64::from(row) * 11.0;
            for col in 0..3 {
                let x = 17.0 + f64::from(col) * 11.0;
                let shadow_d = rr(x, y + 0.8, 8.0, 8.0, 2.2);
                let cap_d = rr(x, y, 8.0, 8.0, 2.2);
                if row == 3 && col == 2 {
                    let _ = write!(
                        keys,
                        r#"<path class="{}" d="{shadow_d}" fill="{}" opacity="0.45"/>"#,
                        class::DEEP,
                        self.accent.deep,
                    );
                    keys.push_str(&fill_class(&cap_d, &self.accent.base, class::BASE));
                    let _ = write!(
                        keys,
                        r#"<path class="{}" d="{}" fill="{}" opacity="0.40"/>"#,
                        class::PALE,
                        rr(x + 1.0, y + 0.8, 6.0, 1.0, 0.5),
                        self.accent.pale,
                    );
                } else {
                    keys.push_str(&fill_with(&shadow_d, gr::INK, r#" opacity="0.45""#));
                    keys.push_str(&fill(&cap_d, &m.silver));
                    keys.push_str(&fill_with(
                        &rr(x + 1.0, y + 0.8, 6.0, 1.0, 0.5),
                        "#ffffff",
                        r#" opacity="0.45""#,
                    ));
                }
            }
        }
        m.defs
            + &ground_shadow("dlp", 32.0, 59.0, 17.5, 1.7, 0.18)
            + &fill(&chassis, &m.dark)
            + &inner_top_rim("1", &chassis, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &chassis, gr::INK, 0.10, 0.30, 0.75, None)
            + &keys
    }

    fn television64(&self) -> String {
        let m = self.metal_defs("tv");
        let left_foot = capsule(18.5, 45.2, 13.5, 52.2, 3.2);
        let right_foot = capsule(45.5, 45.2, 50.5, 52.2, 3.2);
        let bezel = rr(5.0, 11.0, 54.0, 35.5, 4.2);
        let scr = rr(7.0, 13.0, 50.0, 30.2, 2.2);
        let wave = format!(
            r#"<path class="{}" d="M7 33.5C18 26.5 34 38 57 27.5V43.2H7Z" fill="{}" opacity="0.16"/>"#,
            class::PALE,
            self.accent.pale,
        );
        let screen_body = fill(&rect(7.0, 13.0, 50.0, 30.2), &m.screen)
            + &wave
            + &fill("M7 13H34L19 43.2H7Z", &m.glint);
        m.defs
            + &ground_shadow("tv", 32.0, 54.4, 23.0, 1.8, 0.18)
            + &fill(&left_foot, &m.silver)
            + &subtle_contour_stroke("1", &left_foot, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &fill(&right_foot, &m.silver)
            + &subtle_contour_stroke("2", &right_foot, gr::DEEP, 0.14, 0.34, 0.7, None)
            + &fill(&bezel, &m.dark)
            + &inner_top_rim("3", &bezel, gr::HI, 0.34, 1.4, None)
            + &subtle_contour_stroke("3", &bezel, gr::INK, 0.10, 0.28, 0.75, None)
            + &fill(&rr(6.2, 12.2, 51.6, 33.1, 3.0), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
            + &fill_with(&rr(29.5, 44.3, 5.0, 1.0, 0.5), gr::HI, r#" opacity="0.55""#)
    }

    fn pda64(&self) -> String {
        let m = self.metal_defs("pda");
        let stylus = rr(46.8, 12.0, 3.8, 36.0, 1.9);
        let body = rr(14.0, 6.0, 33.6, 52.0, 7.0);
        let scr = rr(18.6, 14.0, 24.4, 24.0, 2.2);
        let nav = circ(30.8, 48.2, 5.2);
        let screen_body = fill(&rect(18.6, 14.0, 24.4, 24.0), &m.screen)
            + &fill("M18.6 14H33L24 38H18.6Z", &m.glint);
        m.defs
            + &ground_shadow("pda", 32.0, 59.0, 16.0, 1.7, 0.18)
            + &fill(&stylus, &m.silver)
            + &subtle_contour_stroke("1", &stylus, gr::DEEP, 0.14, 0.32, 0.7, None)
            + &fill(&rr(46.8, 16.0, 3.8, 1.6, 0.5), gr::DEEP)
            + &fill(&body, &m.dark)
            + &inner_top_rim("2", &body, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("2", &body, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(26.8, 9.2, 8.0, 1.6, 0.8), gr::INK)
            + &fill(&rr(17.2, 12.6, 27.2, 26.8, 3.4), GLASS_BEZEL)
            + &Self::clip("c1", &scr, &screen_body)
            + &fill(&nav, &m.silver)
            + &inner_top_rim("3", &nav, "#ffffff", 0.55, 1.1, None)
            + &subtle_contour_stroke("3", &nav, gr::INK, 0.14, 0.32, 0.7, None)
            + &Self::circle(30.8, 48.2, 2.2, &m.dark)
            + &fill(&rr(17.8, 44.6, 5.2, 2.6, 1.3), &m.silver)
            + &fill(&rr(17.8, 49.4, 5.2, 2.6, 1.3), &m.silver)
            + &fill(&rr(38.6, 44.6, 5.2, 2.6, 1.3), &m.silver)
            + &fill(&rr(38.6, 49.4, 5.2, 2.6, 1.3), &m.silver)
    }

    fn network_wired64(&self) -> String {
        let m = self.metal_defs("eth");
        let plate = rr(6.0, 6.0, 52.0, 52.0, 8.0);
        let bezel = rr(12.0, 12.0, 40.0, 40.0, 5.0);
        let socket = concat!(
            "M18.5 17H45.5C46.6 17 47.5 17.9 47.5 19V36.5C47.5 37.6 46.6 38.5 45.5 38.5",
            "H42V41.2C42 42.2 41.2 43 40.2 43H37.5V45.2C37.5 46.2 36.7 47 35.7 47",
            "H28.3C27.3 47 26.5 46.2 26.5 45.2V43H23.8C22.8 43 22 42.2 22 41.2V38.5",
            "H18.5C17.4 38.5 16.5 37.6 16.5 36.5V19C16.5 17.9 17.4 17 18.5 17Z",
        );
        let mut pins = String::new();
        for idx in 0..8 {
            let x = 19.6 + f64::from(idx) * 3.28;
            pins.push_str(&fill(&rr(x, 17.0, 1.8, 9.0, 0.7), "url(#gold)"));
        }
        m.defs
            + &Self::tone_grad("gold", &self.amber)
            + &ground_shadow("eth", 32.0, 59.0, 22.5, 1.8, 0.18)
            + &fill(&plate, &m.dark)
            + &inner_top_rim("1", &plate, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &plate, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&bezel, &m.silver)
            + &inner_top_rim("2", &bezel, "#ffffff", 0.55, 1.3, None)
            + &subtle_contour_stroke("2", &bezel, gr::INK, 0.14, 0.34, 0.75, None)
            + &fill(socket, gr::INK)
            + &pins
            + &Self::status_led(17.5, 46.5, 1.8, &self.lit)
            + &Self::circle_op(46.5, 46.5, 1.8, gr::DEEP, 0.65)
    }

    fn network_wireless64(&self) -> String {
        let m = self.metal_defs("wfi");
        let disc = circ(32.0, 32.0, 26.0);
        let mut waves = String::new();
        for r in [9.5, 16.5, 23.5] {
            let arc = arc_band(32.0, 43.2, r, 3.4, -134.0, -46.0);
            waves.push_str(&fill_with(
                &arc,
                gr::INK,
                r#" opacity="0.45" transform="translate(0 0.8)""#,
            ));
            waves.push_str(&fill(&arc, &m.screen));
        }
        let glow = format!(
            r#"<circle class="{}" cx="32" cy="43.2" r="5.6" fill="{}" opacity="0.22"/>"#,
            class::LIGHT,
            self.accent.light,
        );
        m.defs
            + &ground_shadow("wfi", 32.0, 58.6, 18.0, 1.8, 0.18)
            + &fill(&disc, &m.dark)
            + &inner_top_rim("1", &disc, gr::HI, 0.38, 1.5, None)
            + &subtle_contour_stroke("1", &disc, gr::INK, 0.10, 0.32, 0.75, None)
            + &Self::circle_stroke(32.0, 32.0, 22.8, gr::HI, 0.14, 1.0)
            + &waves
            + &glow
            + &Self::circle_op(32.0, 44.0, 3.4, gr::INK, 0.45)
            + &fill(&circ(32.0, 43.2, 3.4), &m.screen)
            + &Self::circle_op(31.0, 42.2, 1.0, "#ffffff", 0.55)
    }

    fn network_vpn64(&self) -> String {
        let m = self.metal_defs("vpn");
        let shield = concat!(
            "M32 6C33.4 6 34.8 6.3 36.1 6.8L50.8 12.4C52.7 13.1 54 14.9 54 17V31.5",
            "C54 44.2 44.8 53.2 33.8 57.5C32.6 58 31.4 58 30.2 57.5",
            "C19.2 53.2 10 44.2 10 31.5V17C10 14.9 11.3 13.1 13.2 12.4L27.9 6.8",
            "C29.2 6.3 30.6 6 32 6Z",
        );
        let inner = concat!(
            "M32 10.5C33 10.5 34 10.7 34.9 11.1L47.2 15.8C48.6 16.3 49.6 17.7 49.6 19.2V31.5",
            "C49.6 41.8 42.2 49.2 33.3 52.8C32.5 53.1 31.5 53.1 30.7 52.8",
            "C21.8 49.2 14.4 41.8 14.4 31.5V19.2C14.4 17.7 15.4 16.3 16.8 15.8L29.1 11.1",
            "C30 10.7 31 10.5 32 10.5Z",
        );
        let core = concat!(
            "M32 13.4C32.8 13.4 33.6 13.6 34.3 13.9L44.8 17.9C45.9 18.3 46.7 19.4 46.7 20.6V31.5",
            "C46.7 40.2 40.4 46.6 33 49.7C32.4 50 31.6 50 31 49.7",
            "C23.6 46.6 17.3 40.2 17.3 31.5V20.6C17.3 19.4 18.1 18.3 19.2 17.9L29.7 13.9",
            "C30.4 13.6 31.2 13.4 32 13.4Z",
        );
        let lock_body = rr(23.5, 29.8, 17.0, 13.2, 2.8);
        m.defs
            + &ground_shadow("vpn", 32.0, 58.6, 15.0, 1.7, 0.18)
            + &fill(shield, &m.dark)
            + &inner_top_rim("1", shield, gr::HI, 0.38, 1.5, None)
            + &subtle_contour_stroke("1", shield, gr::INK, 0.10, 0.32, 0.75, None)
            + &fill(inner, &m.silver)
            + &inner_top_rim("2", inner, "#ffffff", 0.55, 1.2, None)
            + &subtle_contour_stroke("2", inner, gr::INK, 0.16, 0.30, 0.75, None)
            + &fill(core, gr::INK)
            + &line(
                "M26.5 30.5V26.2A5.5 5.5 0 0 1 37.5 26.2V30.5",
                &m.silver,
                3.0,
                "round",
            )
            + &fill(&lock_body, &m.screen)
            + &inner_top_rim(
                "3",
                &lock_body,
                &self.accent.pale,
                0.38,
                1.0,
                Some(class::PALE),
            )
            + &Self::circle(32.0, 35.0, 1.9, gr::INK)
            + &fill(&rr(31.0, 35.8, 2.0, 4.0, 1.0), gr::INK)
    }

    fn network_card64(&self) -> String {
        let (silver, base) = self.pcie_card_base64("nic", true);
        let cage = rr(11.5, 22.0, 14.0, 16.5, 2.4);
        let mut pins = String::new();
        for y in [26.4, 28.6, 30.8, 33.0] {
            pins.push_str(&fill(&rr(19.0, y, 3.6, 1.3, 0.5), "url(#gold)"));
        }
        let mut leads = String::new();
        for offset in [35.4, 39.8, 44.2] {
            leads.push_str(&fill_with(
                &rr(offset, 19.2, 1.6, 2.4, 0.5),
                gr::LIGHT,
                r#" opacity="0.72""#,
            ));
            leads.push_str(&fill_with(
                &rr(offset, 38.8, 1.6, 2.4, 0.5),
                gr::LIGHT,
                r#" opacity="0.72""#,
            ));
        }
        base + &fill(&cage, &silver)
            + &inner_top_rim("3", &cage, "#ffffff", 0.55, 1.2, None)
            + &subtle_contour_stroke("3", &cage, gr::INK, 0.14, 0.30, 0.7, None)
            + &fill(&rr(13.2, 24.8, 9.6, 10.8, 1.4), gr::INK)
            + &pins
            + &leads
            + &fill(&rr(31.5, 21.2, 18.0, 18.0, 2.8), gr::INK)
            + &fill(&rr(35.0, 24.7, 11.0, 11.0, 1.6), gr::MID_DARK)
            + &Self::circle(34.2, 36.6, 1.0, &self.amber.light)
            + &Self::status_led(53.8, 21.0, 1.5, &self.lit)
    }

    fn bluetooth64(&self) -> String {
        let pill = rr(14.0, 6.0, 36.0, 52.0, 18.0);
        let rune = "M24 25.44L40 39.25L31.6 46.5V17.5L40 24.75L24 38.56";
        let rune_shadow = format!(
            r#"<path d="{rune}" fill="none" stroke="{}" stroke-opacity="0.30" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round" transform="translate(0 0.9)"/>"#,
            self.blue.ink,
        );
        Self::tone_grad("blu", &self.blue)
            + &ground_shadow("bt", 32.0, 58.8, 14.0, 1.7, 0.18)
            + &fill(&pill, "url(#blu)")
            + &inner_top_rim("1", &pill, &self.blue.pale, 0.48, 1.5, None)
            + &subtle_contour_stroke("1", &pill, &self.blue.ink, 0.12, 0.34, 0.75, None)
            + &rune_shadow
            + &line(rune, &self.blue.pale, 3.2, "round")
    }

    fn media_tape64(&self) -> String {
        let m = self.metal_defs("tap");
        let shell = rr(5.0, 14.0, 54.0, 36.0, 5.8);
        let win = rr(10.5, 24.2, 43.0, 17.6, 4.4);
        let win_body = fill(&rect(10.5, 24.2, 43.0, 17.6), gr::INK)
            + &Self::circle(21.5, 33.0, 7.6, gr::MID_DARK)
            + &Self::circle(42.5, 33.0, 6.4, gr::MID_DARK)
            + &Self::stroke_op("M21.5 40.0H42.5", gr::LIGHT, 0.48, 1.6)
            + &Self::circle(21.5, 33.0, 5.2, &m.silver)
            + &Self::circle(21.5, 33.0, 2.5, gr::INK)
            + &Self::circle(42.5, 33.0, 5.2, &m.silver)
            + &Self::circle(42.5, 33.0, 2.5, gr::INK)
            + &Self::circle(28.0, 38.8, 1.1, gr::LIGHT)
            + &Self::circle(36.0, 38.8, 1.1, gr::LIGHT)
            + &fill("M10.5 24.2H32L23 41.8H10.5Z", &m.glint);
        m.defs
            + &ground_shadow("tap", 32.0, 51.2, 24.5, 2.0, 0.18)
            + &fill(&shell, &m.dark)
            + &inner_top_rim("1", &shell, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &shell, gr::INK, 0.10, 0.30, 0.75, None)
            + &fill(&rr(11.0, 17.5, 42.0, 4.4, 1.8), &m.silver)
            + &Self::clip("c1", &win, &win_body)
            + &subtle_contour_stroke("2", &win, gr::HI, 0.08, 0.24, 0.8, None)
            + &fill_with(
                "M16.5 44.5H47.5L49.5 50H14.5Z",
                gr::INK,
                r#" opacity="0.48""#,
            )
            + &Self::circle(23.5, 47.2, 1.4, gr::INK)
            + &Self::circle(40.5, 47.2, 1.4, gr::INK)
    }

    fn harddisk_ieee1394_64(&self) -> String {
        let m = self.metal_defs("fw");
        let outer = rr(6.0, 16.0, 52.0, 32.0, 7.0);
        let inside = fill(&outer, &m.silver)
            + &fill(&rect(6.0, 16.0, 52.0, 8.5), &m.dark)
            + &Self::stroke_op("M6 24.4H58", gr::INK, 0.32, 0.8)
            + &Self::stroke_op("M6 25.2H58", "#ffffff", 0.52, 0.75)
            + &Self::circle_stroke(26.0, 35.8, 3.1, gr::MID_DARK, 1.0, 1.7)
            + &fill(&rr(23.0, 40.8, 6.0, 1.5, 0.75), gr::MID_DARK)
            + &fill(&rr(23.0, 43.3, 6.0, 1.5, 0.75), gr::MID_DARK)
            + &line(
                "M20 33.3L23.5 29.8M18.2 31.5L21.7 28",
                gr::MID_DARK,
                1.5,
                "round",
            )
            + &fill("M31.2 27.6L34.2 30.6L31.2 33.6L28.2 30.6Z", gr::MID_DARK)
            + &Self::status_led(49.0, 36.5, 1.9, &self.lit);
        m.defs
            + &ground_shadow("fw", 32.0, 49.4, 24.0, 2.2, 0.18)
            + &Self::clip("c1", &outer, &inside)
            + &inner_top_rim("1", &outer, gr::HI, 0.36, 1.5, None)
            + &subtle_contour_stroke("1", &outer, gr::INK, 0.12, 0.32, 0.75, None)
    }

    fn devices64(&self) -> Vec<(&'static str, String)> {
        vec![
            ("computer", self.computer64()),
            ("video-display", self.display64()),
            ("phone", self.phone64()),
            ("tablet", self.tablet64()),
            ("drive-harddisk", self.harddisk_body64("hdd", true)),
            (
                "drive-harddisk-encrypted",
                self.harddisk_body64("hde", false) + &Self::lock_badge64("hdel", 47.0, 35.0, 10.0),
            ),
            ("drive-harddisk-ieee1394", self.harddisk_ieee1394_64()),
            ("drive-multidisk", self.multidisk64()),
            ("drive-removable-media", self.removable_body64("usb", 49.5)),
            (
                "drive-removable-media-encrypted",
                self.removable_body64("usbe", 51.0) + &Self::lock_badge64("usbel", 32.0, 34.0, 9.5),
            ),
            ("drive-optical", self.drive_optical64()),
            ("media-optical", self.media_optical64()),
            ("media-flash", self.media_flash64()),
            ("media-floppy", self.media_floppy64()),
            ("media-tape", self.media_tape64()),
            ("printer", self.printer64()),
            ("scanner", self.scanner64()),
            ("input-keyboard", self.keyboard64()),
            ("input-mouse", self.mouse64()),
            ("input-gaming", self.gaming64()),
            ("input-tablet", self.input_tablet64()),
            ("input-touchpad", self.touchpad64()),
            ("input-dialpad", self.dialpad64()),
            ("ebook-reader", self.ebook64()),
            ("multimedia-player", self.multimedia_player64()),
            ("audio-headphones", self.headphones64()),
            ("audio-headset", self.headset64()),
            ("audio-speakers", self.speakers64()),
            ("audio-card", self.audio_card64()),
            ("microphone", self.microphone64()),
            ("camera-photo", self.camera_photo64()),
            ("camera-video", self.camera_video64()),
            ("camera-web", self.camera_web64()),
            ("video-television", self.television64()),
            ("pda", self.pda64()),
            ("battery", self.battery64()),
            ("uninterruptible-power-supply", self.ups64()),
            ("cpu", self.cpu64()),
            ("gnome-dev-memory", self.memory64()),
            ("modem", self.modem64()),
            ("network-wired", self.network_wired64()),
            ("network-wireless", self.network_wireless64()),
            ("network-vpn", self.network_vpn64()),
            ("network-card", self.network_card64()),
            ("bluetooth", self.bluetooth64()),
        ]
    }

    fn places64(&self) -> Vec<(&'static str, String)> {
        vec![
            ("network-server", self.server64()),
            ("network-workgroup", self.workgroup64()),
        ]
    }
}

impl Pen {
    fn computer24(&self) -> String {
        let m = self.metal_defs24("c2");
        let lid = rr(4.0, 5.0, 16.0, 11.5, 2.0);
        let deck = "M2 16.2H22V17.4C22 18.4 21.1 19 20 19H4C2.9 19 2 18.4 2 17.4Z";
        m.defs
            + &fill(&lid, &m.dark)
            + &inner_top_rim("1", &lid, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(5.5, 6.5, 13.0, 8.2, 1.0), &m.screen)
            + &fill(deck, &m.silver)
            + &inner_top_rim("2", deck, "#ffffff", 0.50, 0.9, None)
            + &fill(&rr(9.5, 16.2, 5.0, 1.2, 0.6), gr::BASE)
    }

    fn display24(&self) -> String {
        let m = self.metal_defs24("d2");
        let bezel = rr(2.0, 3.5, 20.0, 13.5, 2.0);
        let foot = rr(7.2, 19.2, 9.6, 1.8, 0.9);
        m.defs
            + &fill(&foot, &m.silver)
            + &fill("M10.2 16.5H13.8L14.4 19.6H9.6Z", &m.silver)
            + &fill(&bezel, &m.dark)
            + &inner_top_rim("1", &bezel, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(3.5, 5.0, 17.0, 10.5, 1.0), &m.screen)
    }

    fn phone24(&self) -> String {
        let m = self.metal_defs24("p2");
        let body = rr(7.0, 2.0, 10.0, 20.0, 3.0);
        m.defs
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(8.3, 3.4, 7.4, 17.2, 1.8), &m.screen)
            + &fill_class(
                &rr(10.0, 18.8, 4.0, 0.9, 0.45),
                &self.accent.pale,
                class::PALE,
            )
    }

    fn tablet24(&self) -> String {
        let m = self.metal_defs24("t2");
        let body = rr(4.0, 2.0, 16.0, 20.0, 2.6);
        m.defs
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(5.4, 3.4, 13.2, 17.2, 1.5), &m.screen)
            + &fill_class(
                &rr(10.0, 18.8, 4.0, 0.9, 0.45),
                &self.accent.pale,
                class::PALE,
            )
    }

    fn harddisk_body24(&self, prefix: &str, with_led: bool) -> String {
        let m = self.metal_defs24(prefix);
        let outer = rr(2.0, 7.0, 20.0, 10.0, 2.6);
        let mut inside = fill(&outer, &m.dark)
            + &fill(&rect(2.0, 11.0, 20.0, 6.0), &m.silver)
            + &Self::stroke_op("M2 11H22", gr::INK, 0.30, 0.5)
            + &fill(&rr(4.8, 13.4, 8.0, 1.2, 0.6), gr::DEEP);
        if with_led {
            inside.push_str(&Self::circle(18.2, 14.0, 1.0, &self.lit));
        }
        m.defs
            + &Self::clip("c1", &outer, &inside)
            + &inner_top_rim("1", &outer, gr::HI, 0.34, 0.9, None)
    }

    fn multidisk24(&self) -> String {
        let m = self.metal_defs24("md2");
        let mut units = String::new();
        for (idx, top) in [(1, 3.5), (2, 13.0)] {
            let outer = rr(2.0, top, 20.0, 7.5, 2.0);
            let split = top + 3.5;
            let inside = fill(&outer, &m.dark)
                + &fill(&rect(2.0, split, 20.0, 4.0), &m.silver)
                + &fill(&rr(4.8, split + 1.4, 8.0, 1.1, 0.55), gr::DEEP)
                + &Self::circle(18.5, split + 2.0, 0.9, &self.lit);
            let id = idx.to_string();
            units.push_str(&Self::clip(&format!("c{id}"), &outer, &inside));
            units.push_str(&inner_top_rim(&id, &outer, gr::HI, 0.34, 0.85, None));
        }
        m.defs + &units
    }

    fn removable_body24(&self, prefix: &str, led_y: f64) -> String {
        let m = self.metal_defs24(prefix);
        let plug = rr(9.0, 2.0, 6.0, 5.2, 1.0);
        let body = rr(7.0, 6.5, 10.0, 15.5, 2.6);
        m.defs
            + &fill(&plug, &m.silver)
            + &inner_top_rim("1", &plug, "#ffffff", 0.45, 0.8, None)
            + &fill(&rr(10.2, 3.2, 1.3, 1.3, 0.3), gr::INK)
            + &fill(&rr(12.5, 3.2, 1.3, 1.3, 0.3), gr::INK)
            + &fill(&body, &m.dark)
            + &inner_top_rim("2", &body, gr::HI, 0.34, 0.9, None)
            + &Self::circle(12.0, led_y, 0.95, &self.lit)
    }

    fn drive_optical24(&self) -> String {
        let m = self.metal_defs24("op2");
        let outer = rr(2.0, 7.0, 20.0, 10.0, 2.5);
        m.defs
            + &fill(&outer, &m.silver)
            + &inner_top_rim("1", &outer, "#ffffff", 0.50, 0.9, None)
            + &fill(&rr(4.5, 11.2, 10.0, 1.5, 0.75), gr::INK)
            + &fill("M16.8 12.6L18.4 10.6L20 12.6Z", gr::MID_DARK)
            + &fill(&rr(16.8, 13.4, 3.2, 0.8, 0.4), gr::MID_DARK)
    }

    fn media_optical24(&self) -> String {
        let m = self.metal_defs24("ds2");
        let outer = circ(12.0, 12.0, 10.0);
        let hole = circ(12.0, 12.0, 2.0);
        let disc = format!("{outer}{hole}");
        let hub = format!("{}{hole}", circ(12.0, 12.0, 4.2));
        m.defs
            + &fill_with(&disc, &m.silver, r#" fill-rule="evenodd""#)
            + &fill_with(&hub, &m.dark, r#" fill-rule="evenodd""#)
            + &inner_top_rim("1", &outer, "#ffffff", 0.50, 0.9, None)
    }

    fn media_flash24(&self) -> String {
        let m = self.metal_defs24("sd2");
        let card = "M6 2h8.5l5 5V20a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2Z";
        let mut pins = String::new();
        for x in [6.5, 9.0, 11.5] {
            pins.push_str(&fill(&rr(x, 3.8, 1.4, 3.6, 0.4), &m.silver));
        }
        m.defs
            + &fill(card, &m.dark)
            + &inner_top_rim("1", card, gr::HI, 0.34, 0.9, None)
            + &pins
            + &fill(&rr(6.5, 11.5, 11.0, 8.5, 1.2), &m.silver)
    }

    fn media_floppy24(&self) -> String {
        let m = self.metal_defs24("fl2");
        let shell = "M4 2.5h13.5l4 4V20a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 20V4A1.5 1.5 0 0 1 4 2.5Z";
        m.defs
            + &fill(shell, &m.dark)
            + &inner_top_rim("1", shell, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(6.8, 2.5, 9.6, 6.8, 0.8), &m.silver)
            + &fill(&rr(12.8, 4.0, 2.0, 3.6, 0.4), gr::INK)
            + &fill(&rr(5.2, 12.0, 13.6, 9.5, 1.2), &m.silver)
            + &fill_with(
                &rr(7.5, 15.0, 9.0, 1.0, 0.5),
                gr::DEEP,
                r#" opacity="0.55""#,
            )
            + &fill_with(
                &rr(7.5, 17.4, 6.2, 1.0, 0.5),
                gr::DEEP,
                r#" opacity="0.45""#,
            )
    }

    fn printer24(&self) -> String {
        let m = self.metal_defs24("pr2");
        let body = rr(2.5, 7.0, 19.0, 9.5, 2.2);
        m.defs
            + &fill(&rr(6.8, 2.0, 10.4, 6.0, 1.0), gr::HI)
            + &fill(&body, &m.silver)
            + &inner_top_rim("1", &body, "#ffffff", 0.50, 0.9, None)
            + &fill(&rr(4.8, 13.2, 14.4, 2.2, 1.0), gr::INK)
            + &Self::circle(18.5, 10.0, 0.9, &self.lit)
            + &fill(&rr(6.0, 14.5, 12.0, 7.5, 1.0), gr::HI)
            + &fill_with(
                &rr(8.0, 17.2, 8.0, 0.9, 0.45),
                gr::BASE,
                r#" opacity="0.65""#,
            )
            + &fill_with(
                &rr(8.0, 19.2, 5.5, 0.9, 0.45),
                gr::BASE,
                r#" opacity="0.5""#,
            )
    }

    fn scanner24(&self) -> String {
        let m = self.metal_defs24("sc2");
        let base = rr(2.0, 9.5, 20.0, 8.5, 2.2);
        let lid = rr(2.0, 6.0, 20.0, 3.8, 1.8);
        m.defs
            + &fill(&base, &m.silver)
            + &inner_top_rim("1", &base, "#ffffff", 0.50, 0.9, None)
            + &fill(&rr(3.8, 10.5, 16.4, 2.2, 1.0), gr::INK)
            + &fill(&rr(4.5, 11.0, 15.0, 1.2, 0.6), &m.screen)
            + &Self::circle(18.5, 15.2, 0.9, &self.lit)
            + &fill(&lid, &m.dark)
            + &inner_top_rim("2", &lid, gr::HI, 0.34, 0.85, None)
    }

    fn keyboard24(&self) -> String {
        let m = self.metal_defs24("kb2");
        let chassis = rr(2.0, 6.5, 20.0, 11.0, 2.4);
        let mut keys = String::new();
        for (row, y) in [(0, 8.5), (1, 11.2)] {
            for (col, x) in [4.0, 7.2, 10.4, 13.6, 16.8].into_iter().enumerate() {
                let cap = rr(x, y, 2.0, 1.8, 0.4);
                if row == 1 && col == 4 {
                    keys.push_str(&fill_class(&cap, &self.accent.base, class::BASE));
                } else {
                    keys.push_str(&fill(&cap, gr::HI));
                }
            }
        }
        m.defs
            + &fill(&chassis, &m.dark)
            + &inner_top_rim("1", &chassis, gr::HI, 0.34, 0.9, None)
            + &keys
            + &fill(&rr(7.5, 14.2, 9.0, 1.6, 0.6), gr::HI)
    }

    fn mouse24(&self) -> String {
        let m = self.metal_defs24("ms2");
        let body = rr(7.0, 2.5, 10.0, 19.0, 5.0);
        m.defs
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &Self::stroke_op("M12 2.5V9M7 9H17", gr::INK, 0.45, 0.9)
            + &fill(&rr(11.1, 4.3, 1.8, 3.4, 0.9), &m.silver)
    }

    fn gaming24(&self) -> String {
        let m = self.metal_defs24("gm2");
        let left_bumper = "M4.6 7.0C5.0 5.4 6.0 4.8 7.3 4.8H8.8C9.3 4.8 9.6 5.1 9.6 5.6V6.6H4.6Z";
        let right_bumper =
            "M19.4 7.0C19.0 5.4 18.0 4.8 16.7 4.8H15.2C14.7 4.8 14.4 5.1 14.4 5.6V6.6H19.4Z";
        let body = concat!(
            "M12 5.7C14.5 5.7 16.2 5.8 17.6 6.2",
            "C19.2 6.7 20.4 8.2 21.0 10.3",
            "C21.6 12.4 22.2 14.2 22.0 15.8",
            "C21.8 17.6 20.8 19.4 19.2 19.4",
            "C17.8 19.4 17.0 18.1 16.3 16.9",
            "C15.7 15.9 14.6 15.6 12.0 15.6",
            "C9.4 15.6 8.3 15.9 7.7 16.9",
            "C7.0 18.1 6.2 19.4 4.8 19.4",
            "C3.2 19.4 2.2 17.6 2.0 15.8",
            "C1.8 14.2 2.4 12.4 3.0 10.3",
            "C3.6 8.2 4.8 6.7 6.4 6.2",
            "C7.8 5.8 9.5 5.7 12.0 5.7Z",
        );
        let mut buttons = String::new();
        for (bx, by, tint) in [
            (17.2, 9.0, self.amber.light.as_str()),
            (18.8, 10.6, self.recording.as_str()),
            (17.2, 12.2, self.lit.as_str()),
            (15.6, 10.6, self.blue.light.as_str()),
        ] {
            buttons.push_str(&Self::circle(bx, by, 0.78, tint));
        }
        m.defs
            + &fill(left_bumper, &m.silver)
            + &fill(right_bumper, &m.silver)
            + &fill(body, &m.dark)
            + &inner_top_rim("1", body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(5.0, 9.95, 3.6, 1.3, 0.45), &m.silver)
            + &fill(&rr(6.15, 8.8, 1.3, 3.6, 0.45), &m.silver)
            + &Self::circle(9.6, 13.5, 1.5, gr::INK)
            + &Self::circle(9.6, 13.5, 0.9, gr::BASE)
            + &Self::circle(14.4, 13.5, 1.5, gr::INK)
            + &Self::circle(14.4, 13.5, 0.9, gr::BASE)
            + &Self::circle(12.0, 9.4, 0.72, &self.lit)
            + &buttons
    }

    fn input_tablet24(&self) -> String {
        let m = self.metal_defs24("pt2");
        let body = rr(2.0, 5.0, 20.0, 14.0, 2.4);
        m.defs
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(5.0, 7.2, 14.5, 9.6, 1.2), gr::INK)
            + &line("M11.5 15.2L17.5 9.2", &m.silver, 2.0, "round")
    }

    fn ebook24(&self) -> String {
        let m = self.metal_defs24("eb2");
        let body = rr(4.5, 2.0, 15.0, 20.0, 2.4);
        let mut lines = String::new();
        for (y, w) in [(6.5, 7.0), (9.0, 7.0), (11.5, 7.0), (14.0, 4.5)] {
            lines.push_str(&fill_with(
                &rr(8.5, y, w, 1.0, 0.5),
                gr::DEEP,
                r#" opacity="0.6""#,
            ));
        }
        m.defs
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(6.3, 3.8, 11.4, 14.2, 1.1), &m.silver)
            + &lines
            + &fill(&rr(10.0, 19.4, 4.0, 0.9, 0.45), gr::BASE)
    }

    fn multimedia_player24(&self) -> String {
        let m = self.metal_defs24("mm2");
        let body = rr(6.0, 2.0, 12.0, 20.0, 2.8);
        m.defs
            + &fill(&body, &m.silver)
            + &inner_top_rim("1", &body, "#ffffff", 0.50, 0.9, None)
            + &fill(&rr(7.5, 3.5, 9.0, 7.0, 1.2), &m.screen)
            + &Self::circle(12.0, 16.0, 3.8, &m.dark)
            + &Self::circle(12.0, 16.0, 1.5, &m.silver)
    }

    fn headphones24(&self) -> String {
        let m = self.metal_defs24("hp2");
        let left_cup = rr(2.5, 12.5, 4.2, 8.5, 2.1);
        let right_cup = rr(17.3, 12.5, 4.2, 8.5, 2.1);
        m.defs
            + &line("M4.2 14V11a7.8 7.8 0 0 1 15.6 0v3", &m.dark, 2.2, "round")
            + &fill(&rr(4.8, 13.2, 2.8, 7.1, 1.2), gr::INK)
            + &fill(&rr(16.4, 13.2, 2.8, 7.1, 1.2), gr::INK)
            + &fill(&left_cup, &m.silver)
            + &fill(&right_cup, &m.silver)
            + &inner_top_rim("1", &left_cup, "#ffffff", 0.50, 0.85, None)
            + &inner_top_rim("2", &right_cup, "#ffffff", 0.50, 0.85, None)
    }

    fn headset24(&self) -> String {
        let m = self.metal_defs24("hs2");
        let left_cup = rr(2.5, 11.2, 4.2, 8.2, 2.1);
        let right_cup = rr(17.3, 11.2, 4.2, 8.2, 2.1);
        m.defs
            + &line(
                "M4.2 12.8V9.8a7.8 7.8 0 0 1 15.6 0v3",
                &m.dark,
                2.2,
                "round",
            )
            + &fill(&rr(4.8, 12.0, 2.8, 6.8, 1.2), gr::INK)
            + &fill(&rr(16.4, 12.0, 2.8, 6.8, 1.2), gr::INK)
            + &line("M4.8 19.2c0 1.2 1.2 1.8 2.8 1.8h2.6", &m.dark, 1.4, "round")
            + &fill(&left_cup, &m.silver)
            + &fill(&right_cup, &m.silver)
            + &inner_top_rim("1", &left_cup, "#ffffff", 0.50, 0.85, None)
            + &inner_top_rim("2", &right_cup, "#ffffff", 0.50, 0.85, None)
            + &fill(&rr(9.5, 19.8, 3.2, 2.2, 1.1), &m.dark)
    }

    fn speakers24(&self) -> String {
        let m = self.metal_defs24("sp2");
        let cabinet = rr(5.5, 2.0, 13.0, 20.0, 2.8);
        m.defs
            + &fill(&cabinet, &m.dark)
            + &inner_top_rim("1", &cabinet, gr::HI, 0.34, 0.9, None)
            + &Self::circle(12.0, 7.0, 2.4, gr::INK)
            + &Self::circle(12.0, 7.0, 1.5, &m.silver)
            + &Self::circle(12.0, 7.0, 0.8, gr::INK)
            + &Self::circle(12.0, 15.2, 4.6, gr::INK)
            + &Self::circle(12.0, 15.2, 3.5, &m.silver)
            + &Self::circle(12.0, 15.2, 1.6, gr::INK)
    }

    fn microphone24(&self) -> String {
        let m = self.metal_defs24("mc2");
        let capsule = rr(8.5, 2.0, 7.0, 11.5, 3.5);
        let inside = fill(&rect(8.5, 2.0, 7.0, 7.0), &m.silver)
            + &fill(&rect(8.5, 9.0, 7.0, 4.5), &m.dark)
            + &fill(&rr(10.2, 4.2, 3.6, 0.9, 0.45), gr::DEEP)
            + &fill(&rr(10.2, 6.2, 3.6, 0.9, 0.45), gr::DEEP);
        m.defs
            + &line(
                "M6.5 10.5a5.5 5.5 0 0 0 11 0M12 16v4.5",
                &m.dark,
                1.6,
                "round",
            )
            + &fill(&rr(8.2, 20.0, 7.6, 2.0, 1.0), &m.silver)
            + &Self::clip("c1", &capsule, &inside)
            + &inner_top_rim("1", &capsule, "#ffffff", 0.45, 0.85, None)
    }

    fn camera_photo24(&self) -> String {
        let m = self.metal_defs24("cm2");
        let body = rr(2.0, 6.2, 20.0, 14.0, 3.0);
        let prism = "M8 6.5L9.1 4.2H14.9L16 6.5Z";
        let top_deck = format!(
            concat!(
                "<defs>",
                r#"<linearGradient id="cd2" gradientUnits="userSpaceOnUse" x1="0" y1="4.2" x2="0" y2="9.4">"#,
                r#"<stop offset="0%" stop-color="{hi}"/><stop offset="100%" stop-color="{light}"/>"#,
                "</linearGradient>",
                "</defs>",
            ),
            hi = gr::HI,
            light = gr::LIGHT,
        );
        let inside = fill(&body, &m.dark) + &fill(&rect(2.0, 6.2, 20.0, 3.2), "url(#cd2)");
        m.defs
            + &top_deck
            + &Self::clip("c1", &body, &inside)
            + &inner_top_rim("1", &body, "#ffffff", 0.45, 0.85, None)
            + &fill(prism, "url(#cd2)")
            + &Self::circle(12.0, 13.4, 4.8, &m.silver)
            + &Self::circle(12.0, 13.4, 3.2, gr::INK)
            + &Self::circle_op(10.8, 12.2, 0.85, "#ffffff", 0.72)
    }

    fn camera_video24(&self) -> String {
        let m = self.metal_defs24("cv2");
        let body = rr(2.0, 7.0, 14.5, 10.0, 2.6);
        let cone = "M16.5 10l5-2.5a.7.7 0 0 1 1 .6v7.8a.7.7 0 0 1-1 .6L16.5 14Z";
        m.defs
            + &fill(cone, &m.silver)
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &Self::circle(5.2, 10.0, 1.0, &self.recording)
    }

    fn camera_web24(&self) -> String {
        let m = self.metal_defs24("wb2");
        let head = circ(12.0, 9.8, 7.2);
        let foot = rr(6.5, 18.8, 11.0, 2.8, 1.4);
        m.defs
            + &fill(&foot, &m.silver)
            + &fill("M10.5 15.5h3v3.5h-3Z", &m.silver)
            + &fill(&head, &m.dark)
            + &inner_top_rim("1", &head, gr::HI, 0.34, 0.9, None)
            + &Self::circle(12.0, 9.8, 3.6, &m.silver)
            + &Self::circle(12.0, 9.8, 2.2, gr::INK)
            + &Self::circle_op(11.1, 8.9, 0.65, "#ffffff", 0.72)
            + &Self::circle(12.0, 4.6, 0.7, &self.lit)
    }

    fn modem24(&self) -> String {
        let m = self.metal_defs24("mo2");
        let body = rr(2.0, 12.5, 20.0, 7.5, 2.5);
        let inside = fill(&body, &m.dark)
            + &fill(&rect(2.0, 14.8, 20.0, 5.2), &m.silver)
            + &Self::circle(6.0, 17.2, 0.9, &self.lit)
            + &Self::circle(9.2, 17.2, 0.9, &self.lit)
            + &Self::circle(12.4, 17.2, 0.9, &self.lit);
        m.defs
            + &line("M7 13L5.5 5M17 13l1.5-8", &m.dark, 1.6, "round")
            + &Self::clip("c1", &body, &inside)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.85, None)
    }

    fn server24(&self) -> String {
        let m = self.metal_defs24("sv2");
        let tower = rr(5.5, 2.0, 13.0, 20.0, 2.4);
        let mut sleds = String::new();
        for y in [4.0, 8.5, 13.0] {
            sleds.push_str(&fill(&rr(7.5, y, 9.0, 3.0, 0.9), gr::INK));
            sleds.push_str(&Self::circle(15.0, y + 1.5, 0.75, &self.lit));
        }
        m.defs
            + &fill(&tower, &m.dark)
            + &inner_top_rim("1", &tower, gr::HI, 0.34, 0.9, None)
            + &sleds
            + &fill(&rr(8.0, 18.0, 8.0, 1.1, 0.55), gr::INK)
    }

    fn workgroup24(&self) -> String {
        let m = self.metal_defs24("wg2");
        let mut nodes = String::new();
        for (idx, (x, y)) in [(8.0, 2.5), (2.0, 15.0), (14.0, 15.0)]
            .into_iter()
            .enumerate()
        {
            let bezel = rr(x, y, 8.0, 6.0, 1.2);
            let id = (idx + 1).to_string();
            nodes.push_str(&fill(&bezel, &m.dark));
            nodes.push_str(&inner_top_rim(&id, &bezel, gr::HI, 0.34, 0.7, None));
            nodes.push_str(&fill(&rr(x + 1.2, y + 1.2, 5.6, 3.6, 0.6), &m.screen));
        }
        m.defs + &line("M12 9v3.5M6 15.5v-3h12v3", gr::DEEP, 1.4, "round") + &nodes
    }

    fn battery24(&self) -> String {
        let m = self.metal_defs24("bt2");
        let cap = rr(9.2, 2.0, 5.6, 2.6, 0.9);
        let body = rr(6.5, 4.2, 11.0, 17.8, 2.4);
        m.defs
            + &fill(&cap, &m.silver)
            + &inner_top_rim("1", &cap, "#ffffff", 0.45, 0.8, None)
            + &fill(&body, &m.dark)
            + &inner_top_rim("2", &body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(8.2, 6.2, 7.6, 11.6, 1.2), gr::INK)
            + &fill(&rr(8.9, 9.2, 6.2, 7.9, 0.8), &m.screen)
            + &Self::circle(12.0, 19.9, 0.85, &self.lit)
    }

    fn ups24(&self) -> String {
        let m = self.metal_defs24("up2");
        let tower = rr(5.5, 2.0, 13.0, 20.0, 2.4);
        let mut outlets = String::new();
        for y in [10.2, 15.6] {
            outlets.push_str(&fill(&rr(7.8, y, 8.4, 4.0, 1.2), &m.silver));
            outlets.push_str(&fill(&rr(9.6, y + 1.1, 1.2, 1.8, 0.4), gr::INK));
            outlets.push_str(&fill(&rr(13.2, y + 1.1, 1.2, 1.8, 0.4), gr::INK));
        }
        m.defs
            + &fill(&tower, &m.dark)
            + &inner_top_rim("1", &tower, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(7.2, 4.0, 9.6, 4.2, 1.1), gr::INK)
            + &fill(&rr(8.2, 5.4, 5.2, 1.4, 0.7), &m.screen)
            + &Self::circle(15.2, 6.1, 0.75, &self.lit)
            + &outlets
    }

    fn cpu24(&self) -> String {
        let m = self.metal_defs24("cp2");
        let sub = rr(4.5, 4.5, 15.0, 15.0, 2.2);
        let ihs = rr(7.2, 7.2, 9.6, 9.6, 1.4);
        let mut pins = String::new();
        for pos in [7.2, 11.2, 15.2] {
            pins.push_str(&fill(&rr(pos, 2.0, 1.6, 3.0, 0.5), &self.amber.base));
            pins.push_str(&fill(&rr(pos, 19.0, 1.6, 3.0, 0.5), &self.amber.base));
            pins.push_str(&fill(&rr(2.0, pos, 3.0, 1.6, 0.5), &self.amber.base));
            pins.push_str(&fill(&rr(19.0, pos, 3.0, 1.6, 0.5), &self.amber.base));
        }
        m.defs
            + &pins
            + &fill(&sub, &m.dark)
            + &inner_top_rim("1", &sub, gr::HI, 0.34, 0.9, None)
            + &fill(&ihs, &m.silver)
            + &inner_top_rim("2", &ihs, "#ffffff", 0.50, 0.8, None)
            + &fill("M6 18L7.8 18L6 16.2Z", &self.amber.light)
    }

    fn memory24(&self) -> String {
        let m = self.metal_defs24("rm2");
        let pcb = concat!(
            "M3.8 6H20.2C21.2 6 22 6.8 22 7.8V16.6C22 17.5 21.3 18.2 20.4 18.2",
            "H15.2V16.4H13.4V18.2H3.6C2.7 18.2 2 17.5 2 16.6V7.8C2 6.8 2.8 6 3.8 6Z",
        );
        let mut inside = fill(pcb, &m.dark);
        for x in [3.5, 7.9, 12.3, 16.7] {
            inside.push_str(&fill(&rr(x, 8.0, 3.4, 6.2, 0.7), gr::INK));
        }
        for x in [3.6, 5.8, 8.0, 10.2, 15.8, 18.0, 19.8] {
            inside.push_str(&fill(&rr(x, 15.8, 1.2, 2.6, 0.3), &self.amber.base));
        }
        m.defs + &Self::clip("c1", pcb, &inside) + &inner_top_rim("1", pcb, gr::HI, 0.34, 0.9, None)
    }

    fn audio_card24(&self) -> String {
        let (silver, base) = self.pcie_card_base24("au2", false);
        let mut jacks = String::new();
        for (cy, color) in [
            (8.0, self.lit.as_str()),
            (11.5, self.recording.as_str()),
            (15.0, self.blue.base.as_str()),
        ] {
            jacks.push_str(&Self::circle(18.2, cy, 1.4, color));
            jacks.push_str(&Self::circle(18.2, cy, 0.6, gr::INK));
        }
        base + &fill(&rr(7.4, 8.2, 6.2, 6.2, 1.0), gr::INK)
            + &fill(&rr(8.8, 9.6, 3.4, 3.4, 0.6), &silver)
            + &jacks
    }

    fn touchpad24(&self) -> String {
        let m = self.metal_defs24("tp2");
        let frame = rr(2.0, 2.0, 20.0, 20.0, 3.2);
        m.defs
            + &fill(&frame, &m.silver)
            + &inner_top_rim("1", &frame, "#ffffff", 0.55, 0.9, None)
            + &fill(&rr(3.6, 3.6, 16.8, 16.8, 2.0), &m.dark)
            + &Self::stroke_op("M3.6 16.2H20.4M12 16.2V20.4", gr::INK, 0.50, 0.9)
            + &Self::stroke_op("M3.6 17.0H20.4", "#ffffff", 0.15, 0.5)
    }

    fn dialpad24(&self) -> String {
        let m = self.metal_defs24("dl2");
        let chassis = rr(4.5, 2.0, 15.0, 20.0, 2.8);
        let mut keys = String::new();
        for (row, y) in [4.2, 8.1, 12.0, 15.9].into_iter().enumerate() {
            for (col, x) in [6.6, 10.6, 14.6].into_iter().enumerate() {
                let cap = rr(x, y, 2.8, 2.8, 0.7);
                if row == 3 && col == 2 {
                    keys.push_str(&fill_class(&cap, &self.accent.base, class::BASE));
                } else {
                    keys.push_str(&fill(&cap, gr::HI));
                }
            }
        }
        m.defs
            + &fill(&chassis, &m.dark)
            + &inner_top_rim("1", &chassis, gr::HI, 0.34, 0.9, None)
            + &keys
    }

    fn television24(&self) -> String {
        let m = self.metal_defs24("tv2");
        let bezel = rr(2.0, 4.0, 20.0, 13.8, 1.8);
        m.defs
            + &line(
                "M7.4 17.4L5.2 20.4M16.6 17.4L18.8 20.4",
                &m.silver,
                1.6,
                "round",
            )
            + &fill(&bezel, &m.dark)
            + &inner_top_rim("1", &bezel, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(3.0, 5.0, 18.0, 11.6, 0.9), &m.screen)
    }

    fn pda24(&self) -> String {
        let m = self.metal_defs24("pd2");
        let body = rr(5.2, 2.0, 12.8, 20.0, 2.6);
        m.defs
            + &fill(&rr(17.4, 4.5, 1.8, 13.5, 0.9), &m.silver)
            + &fill(&body, &m.dark)
            + &inner_top_rim("1", &body, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(6.8, 4.2, 9.6, 9.8, 1.1), &m.screen)
            + &Self::circle(11.6, 17.8, 2.2, &m.silver)
            + &Self::circle(11.6, 17.8, 0.9, &m.dark)
            + &Self::circle(7.6, 17.8, 0.9, &m.silver)
            + &Self::circle(15.6, 17.8, 0.9, &m.silver)
    }

    fn network_wired24(&self) -> String {
        let m = self.metal_defs24("et2");
        let plate = rr(2.0, 2.0, 20.0, 20.0, 3.2);
        let socket = "M6.5 6.5H17.5V14H15.2V16H14V17.6H10V16H8.8V14H6.5Z";
        let mut pins = String::new();
        for x in [7.8, 10.0, 12.2, 14.4] {
            pins.push_str(&fill(&rr(x, 6.5, 1.1, 3.6, 0.3), &self.amber.base));
        }
        m.defs
            + &fill(&plate, &m.dark)
            + &inner_top_rim("1", &plate, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(4.5, 4.5, 15.0, 15.0, 2.0), &m.silver)
            + &fill(socket, gr::INK)
            + &pins
            + &Self::circle(16.8, 17.0, 0.95, &self.lit)
    }

    fn network_wireless24(&self) -> String {
        let m = self.metal_defs24("wf2");
        let disc = circ(12.0, 12.0, 10.0);
        let arc1 = arc_band(12.0, 16.4, 4.6, 1.5, -135.0, -45.0);
        let arc2 = arc_band(12.0, 16.4, 8.4, 1.5, -135.0, -45.0);
        m.defs
            + &fill(&disc, &m.dark)
            + &inner_top_rim("1", &disc, gr::HI, 0.34, 0.9, None)
            + &fill(&arc1, &m.screen)
            + &fill(&arc2, &m.screen)
            + &fill(&circ(12.0, 16.4, 1.5), &m.screen)
    }

    fn network_vpn24(&self) -> String {
        let m = self.metal_defs24("vp2");
        let shield = concat!(
            "M12 2L19.5 4.9C20 5.1 20.4 5.6 20.4 6.2V11.8",
            "C20.4 16.8 16.8 20.2 12.6 21.8C12.2 22 11.8 22 11.4 21.8",
            "C7.2 20.2 3.6 16.8 3.6 11.8V6.2C3.6 5.6 4 5.1 4.5 4.9Z",
        );
        let inner = concat!(
            "M12 4.1L18.1 6.4V11.8C18.1 15.7 15.3 18.5 12 19.8",
            "C8.7 18.5 5.9 15.7 5.9 11.8V6.4Z",
        );
        m.defs
            + &fill(shield, &m.dark)
            + &inner_top_rim("1", shield, gr::HI, 0.34, 0.9, None)
            + &Self::stroke_op(inner, &m.silver, 0.85, 1.0)
            + &line(
                "M9.8 11.5V9.8A2.2 2.2 0 0 1 14.2 9.8V11.5",
                &m.silver,
                1.3,
                "round",
            )
            + &fill(&rr(8.4, 11.2, 7.2, 5.6, 1.2), &m.screen)
            + &Self::circle(12.0, 13.8, 0.9, gr::INK)
    }

    fn network_card24(&self) -> String {
        let (silver, base) = self.pcie_card_base24("nc2", true);
        base + &fill(&rr(5.2, 8.2, 5.2, 6.6, 1.0), &silver)
            + &fill(&rr(6.0, 9.6, 3.4, 3.8, 0.6), gr::INK)
            + &fill(&rr(12.6, 8.4, 6.4, 6.4, 1.0), gr::INK)
            + &fill(&rr(14.0, 9.8, 3.6, 3.6, 0.5), gr::MID_DARK)
            + &Self::circle(19.8, 7.6, 0.85, &self.lit)
    }

    fn bluetooth24(&self) -> String {
        let pill = rr(5.0, 2.0, 14.0, 20.0, 7.0);
        Self::tone_grad("bl2", &self.blue)
            + &fill(&pill, "url(#bl2)")
            + &inner_top_rim("1", &pill, &self.blue.pale, 0.45, 0.9, None)
            + &line(
                "M8.8 9.2L15.2 14.8L11.8 17.8V6.2L15.2 9.2L8.8 14.8",
                &self.blue.pale,
                1.5,
                "round",
            )
    }

    fn media_tape24(&self) -> String {
        let m = self.metal_defs24("ta2");
        let shell = rr(2.0, 5.0, 20.0, 14.0, 2.4);
        m.defs
            + &fill(&shell, &m.dark)
            + &inner_top_rim("1", &shell, gr::HI, 0.34, 0.9, None)
            + &fill(&rr(4.2, 8.2, 15.6, 7.6, 1.8), gr::INK)
            + &Self::stroke_op("M8.5 14.4H15.5", gr::LIGHT, 0.55, 1.0)
            + &Self::circle(8.5, 12.0, 2.6, &m.silver)
            + &Self::circle(8.5, 12.0, 1.1, gr::INK)
            + &Self::circle(15.5, 12.0, 2.6, &m.silver)
            + &Self::circle(15.5, 12.0, 1.1, gr::INK)
            + &fill_with("M6.8 17.2H17.2L18 19H6Z", gr::INK, r#" opacity="0.50""#)
    }

    fn harddisk_ieee1394_24(&self) -> String {
        let m = self.metal_defs24("fw2");
        let outer = rr(2.0, 6.0, 20.0, 12.0, 2.6);
        let inside = fill(&outer, &m.silver)
            + &fill(&rect(2.0, 6.0, 20.0, 3.6), &m.dark)
            + &Self::stroke_op("M2 9.6H22", gr::INK, 0.30, 0.5)
            + &Self::circle_stroke(9.5, 13.6, 1.6, gr::MID_DARK, 1.0, 1.0)
            + &fill(&rr(8.0, 16.0, 3.0, 0.9, 0.45), gr::MID_DARK)
            + &line("M6.4 12.1L8.1 10.4", gr::MID_DARK, 1.0, "round")
            + &fill("M12.1 10L13.4 11.3L12.1 12.6L10.8 11.3Z", gr::MID_DARK)
            + &Self::circle(18.2, 13.8, 1.0, &self.lit);
        m.defs
            + &Self::clip("c1", &outer, &inside)
            + &inner_top_rim("1", &outer, gr::HI, 0.34, 0.9, None)
    }

    fn devices24(&self) -> Vec<(&'static str, String)> {
        vec![
            ("computer", self.computer24()),
            ("video-display", self.display24()),
            ("phone", self.phone24()),
            ("tablet", self.tablet24()),
            ("drive-harddisk", self.harddisk_body24("hd2", true)),
            (
                "drive-harddisk-encrypted",
                self.harddisk_body24("he2", false) + &Self::lock_badge24(17.2, 13.0, 3.8),
            ),
            ("drive-harddisk-ieee1394", self.harddisk_ieee1394_24()),
            ("drive-multidisk", self.multidisk24()),
            ("drive-removable-media", self.removable_body24("us2", 18.5)),
            (
                "drive-removable-media-encrypted",
                self.removable_body24("ue2", 19.2) + &Self::lock_badge24(12.0, 13.0, 3.8),
            ),
            ("drive-optical", self.drive_optical24()),
            ("media-optical", self.media_optical24()),
            ("media-flash", self.media_flash24()),
            ("media-floppy", self.media_floppy24()),
            ("media-tape", self.media_tape24()),
            ("printer", self.printer24()),
            ("scanner", self.scanner24()),
            ("input-keyboard", self.keyboard24()),
            ("input-mouse", self.mouse24()),
            ("input-gaming", self.gaming24()),
            ("input-tablet", self.input_tablet24()),
            ("input-touchpad", self.touchpad24()),
            ("input-dialpad", self.dialpad24()),
            ("ebook-reader", self.ebook24()),
            ("multimedia-player", self.multimedia_player24()),
            ("audio-headphones", self.headphones24()),
            ("audio-headset", self.headset24()),
            ("audio-speakers", self.speakers24()),
            ("audio-card", self.audio_card24()),
            ("microphone", self.microphone24()),
            ("camera-photo", self.camera_photo24()),
            ("camera-video", self.camera_video24()),
            ("camera-web", self.camera_web24()),
            ("video-television", self.television24()),
            ("pda", self.pda24()),
            ("battery", self.battery24()),
            ("uninterruptible-power-supply", self.ups24()),
            ("cpu", self.cpu24()),
            ("gnome-dev-memory", self.memory24()),
            ("modem", self.modem24()),
            ("network-wired", self.network_wired24()),
            ("network-wireless", self.network_wireless24()),
            ("network-vpn", self.network_vpn24()),
            ("network-card", self.network_card24()),
            ("bluetooth", self.bluetooth24()),
        ]
    }

    fn places24(&self) -> Vec<(&'static str, String)> {
        vec![
            ("network-server", self.server24()),
            ("network-workgroup", self.workgroup24()),
        ]
    }
}

/// Writes every device, and the network places drawn as devices.
pub fn write(theme: &Theme) -> io::Result<()> {
    let pen = Pen {
        accent: Tones::of("teal"),
        amber: Tones::of("amber"),
        blue: Tones::of("blue"),
        lit: Tones::of("green").base,
        recording: Tones::of("pink").base,
    };
    for size in ["scalable", "24x24", "16x16"] {
        theme.clear(size, "devices")?;
    }
    for (context, large, small) in [
        ("devices", pen.devices64(), pen.devices24()),
        ("places", pen.places64(), pen.places24()),
    ] {
        for ((name, large), (_, small)) in large.iter().zip(&small) {
            theme.write("scalable", context, name, &svg(large, 64))?;
            theme.write("24x24", context, name, &svg(small, 24))?;
            let drawn = SYMBOLIC_ALIASES
                .iter()
                .find(|(alias, _)| *alias == *name)
                .map_or(*name, |(_, drawn)| *drawn);
            let Some(tiny) = theme.symbolic(drawn)? else {
                panic!("{name} has no symbolic drawing");
            };
            theme.write(
                "16x16",
                context,
                name,
                &tiny.replace(r##"fill="#2e3436""##, &format!(r#"fill="{}""#, gr::BASE)),
            )?;
        }
    }
    for (target, name) in LINKS {
        for size in ["scalable", "24x24", "16x16"] {
            theme.link(size, "devices", name, target)?;
        }
    }
    for context in ["devices", "places"] {
        theme.mirror("16x16", context)?;
        theme.mirror("24x24", context)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn test_pen() -> Pen {
        Pen {
            accent: Tones::of("teal"),
            amber: Tones::of("amber"),
            blue: Tones::of("blue"),
            lit: Tones::of("green").base,
            recording: Tones::of("pink").base,
        }
    }

    #[test]
    fn devices_have_matching_64_and_24_names_including_encrypted_drives() {
        let pen = test_pen();
        let names64: Vec<&str> = pen.devices64().into_iter().map(|(name, _)| name).collect();
        let names24: Vec<&str> = pen.devices24().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names64, names24);
        assert!(names64.contains(&"drive-harddisk-encrypted"));
        assert!(names64.contains(&"drive-removable-media-encrypted"));

        let canonical: HashSet<&str> = names64.iter().copied().collect();
        assert_eq!(canonical.len(), names64.len());

        let mut linked = HashSet::new();
        for (target, link) in LINKS {
            assert!(
                canonical.contains(target),
                "link target `{target}` is not a canonical device"
            );
            assert!(
                !canonical.contains(link),
                "link name `{link}` collides with a canonical device"
            );
            assert!(linked.insert(link), "duplicate link name `{link}`");
        }

        let mut aliased = HashSet::new();
        for (alias, _) in SYMBOLIC_ALIASES {
            assert!(
                canonical.contains(alias),
                "symbolic alias `{alias}` is not a canonical device"
            );
            assert!(aliased.insert(alias), "duplicate symbolic alias `{alias}`");
        }

        let places64: Vec<&str> = pen.places64().into_iter().map(|(name, _)| name).collect();
        let places24: Vec<&str> = pen.places24().into_iter().map(|(name, _)| name).collect();
        assert_eq!(places64, places24);
    }

    #[test]
    fn generated_device_svgs_parse_with_unique_ids_and_no_css_vars_or_rounded_rects() {
        let pen = test_pen();
        for (size, items) in [
            (64, pen.devices64()),
            (64, pen.places64()),
            (24, pen.devices24()),
            (24, pen.places24()),
        ] {
            for (name, body) in items {
                let doc = svg(&body, size);
                assert!(
                    !doc.contains("var(--"),
                    "{name}@{size} must not use CSS custom properties"
                );
                assert!(
                    !doc.contains("<rect"),
                    "{name}@{size} must use path primitives instead of <rect>"
                );
                if size == 24 {
                    assert!(
                        !doc.contains("ground-shadow"),
                        "{name}@24 must not include a grounding shadow"
                    );
                }
                let mut ids = HashSet::new();
                for part in doc.split(" id=\"").skip(1) {
                    let id = part
                        .split('"')
                        .next()
                        .expect("id attribute has a closing quote");
                    assert!(ids.insert(id), "{name}@{size} has duplicate defs id `{id}`");
                }
                resvg::usvg::Tree::from_data(doc.as_bytes(), &resvg::usvg::Options::default())
                    .unwrap_or_else(|err| panic!("{name}@{size} failed usvg parse: {err}"));
            }
        }
    }
}
