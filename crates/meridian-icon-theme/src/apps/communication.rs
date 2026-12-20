//! Sculpted communication, chat, mail, and feed app icons.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dgrad, satin_shape, silver_metal, vgrad, vgrad3};
use crate::{
    draw::{circ, f2, fill, ground_shadow, inner_top_rim, line, rr, subtle_contour_stroke},
    marks::{arc_band, capsule, on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

/// Symlink aliases mapping desktop, Flatpak, RPM, Arch, and `AppImage` icon
/// names to canonical communication icons.
pub const LINKS: &[AliasGroup] = &[
    (
        "discord",
        &["com.discordapp.Discord", "discord-bin", "discord-ptb"],
    ),
    ("discord-canary", &["com.discordapp.DiscordCanary"]),
    ("vesktop", &["dev.vencord.Vesktop"]),
    (
        "telegram",
        &[
            "org.telegram.desktop",
            "io.github.tdesktop_x64.TDesktop",
            "telegram-desktop",
            "telegram-desktop-bin",
            "snap.telegram-desktop.",
        ],
    ),
    (
        "signal-desktop",
        &["org.signal.Signal", "signal-desktop-beta"],
    ),
    (
        "element-desktop",
        &[
            "im.riot.Riot",
            "io.element.Element",
            "Element",
            "element",
            "element-desktop-bin",
        ],
    ),
    ("slack", &["com.slack.Slack"]),
    (
        "thunderbird",
        &[
            "org.mozilla.Thunderbird",
            "thunderbird-bin",
            "thunderbird-icon",
            "thunderbird-mozilla-build",
        ],
    ),
    ("betterbird", &["eu.betterbird.Betterbird"]),
    (
        "internet-mail",
        &[
            "email",
            "mail-client",
            "io.elementary.mail",
            "org.xfce.mailreader",
            "preferences-mail",
        ],
    ),
    (
        "proton-mail",
        &[
            "protonmail-bridge",
            "ch.protonmail.protonmail-bridge",
            "ProtonMail_Bridge",
        ],
    ),
    ("Zoom", &["us.zoom.Zoom", "zoom-desktop", "zoom-icon"]),
    (
        "teams-for-linux",
        &[
            "com.github.IsmaelMartinez.teams_for_linux",
            "appimagekit-teams-for-linux",
            "teams",
        ],
    ),
    (
        "whatsapp",
        &[
            "com.github.eneshecan.WhatsAppForLinux",
            "io.github.mimbrero.WhatsAppDesktop",
            "whatsapp-desktop",
            "whatsapp-for-linux",
            "whatsdesk",
            "whatsapp-nativefier",
        ],
    ),
    ("viber", &["com.viber.Viber"]),
    ("hexchat", &["io.github.Hexchat"]),
    (
        "mattermost",
        &[
            "com.mattermost.Desktop",
            "mattermost-desktop",
            "mattermost-desktop-bin",
        ],
    ),
    (
        "rocketchat",
        &["chat.rocket.RocketChat", "rocketchat-desktop"],
    ),
    ("zulip", &["org.zulip.Zulip"]),
    ("mumble", &["info.mumble.Mumble"]),
    (
        "teamspeak3",
        &["com.teamspeak.TeamSpeak", "com.teamspeak.TeamSpeak3"],
    ),
    ("jami", &["net.jami.Jami", "jami-gnome"]),
    ("session-desktop", &["appimagekit-session-desktop"]),
    ("tokodon", &["org.kde.tokodon"]),
    ("ferdium", &["org.ferdium.Ferdium"]),
    ("fbmessenger", &["messengerfordesktop"]),
    ("akregator", &["org.kde.akregator"]),
];

/// Returns the 30 canonical communication, chat, mail, and feed app icons.
pub fn icons() -> Vec<AppIcon> {
    let violet = Tones::app("violet");
    let amber = Tones::app("amber");
    vec![
        ("discord", discord_mascot(&violet)),
        ("discord-canary", discord_mascot(&amber)),
        ("vesktop", vesktop()),
        ("telegram", telegram()),
        ("signal-desktop", signal_desktop()),
        ("element-desktop", element_desktop()),
        ("slack", slack()),
        ("thunderbird", thunderbird()),
        ("betterbird", betterbird()),
        ("internet-mail", internet_mail()),
        ("proton-mail", proton_mail()),
        ("Zoom", zoom()),
        ("teams-for-linux", teams_for_linux()),
        ("whatsapp", whatsapp()),
        ("viber", viber()),
        ("hexchat", hexchat()),
        ("org.gnome.Fractal", fractal()),
        ("mattermost", mattermost()),
        ("rocketchat", rocketchat()),
        ("zulip", zulip()),
        ("mumble", mumble()),
        ("teamspeak3", teamspeak3()),
        ("jami", jami()),
        ("session-desktop", session_desktop()),
        ("tokodon", tokodon()),
        ("ferdium", ferdium()),
        ("fbmessenger", fbmessenger()),
        ("akregator", akregator()),
        ("com.gitlab.newsflash", newsflash()),
        ("internet-chat", internet_chat()),
    ]
}

fn round_bubble(
    cx: f64,
    cy: f64,
    r: f64,
    tail: (f64, f64),
    start_deg: f64,
    end_deg: f64,
) -> String {
    let p0 = on_circle(cx, cy, r, start_deg);
    let p1 = on_circle(cx, cy, r, end_deg);
    let q1 = (
        tail.0 + (p1.0 - tail.0) * 0.16,
        tail.1 + (p1.1 - tail.1) * 0.16,
    );
    let q0 = (
        tail.0 + (p0.0 - tail.0) * 0.16,
        tail.1 + (p0.1 - tail.1) * 0.16,
    );
    let rad = f2(r);
    format!(
        "M{} {}A{rad} {rad} 0 1 1 {} {}L{} {}Q{} {} {} {}Z",
        f2(p0.0),
        f2(p0.1),
        f2(p1.0),
        f2(p1.1),
        f2(q1.0),
        f2(q1.1),
        f2(tail.0),
        f2(tail.1),
        f2(q0.0),
        f2(q0.1),
    )
}

fn handset_path(cx: f64, cy: f64, scale: f64) -> String {
    let pt = |lx: f64, ly: f64| format!("{} {}", f2(cx + lx * scale), f2(cy + ly * scale));
    format!(
        "M{}C{} {} {}L{}C{} {} {}L{}C{} {} {}L{}C{} {} {}L{}C{} {} {}C{} {} {}C{} {} {}Z",
        pt(-9.6, -8.4),
        pt(-10.6, -9.6),
        pt(-8.6, -11.6),
        pt(-6.6, -11.2),
        pt(-3.6, -9.6),
        pt(-2.2, -8.8),
        pt(-1.6, -7.2),
        pt(-2.4, -5.8),
        pt(-4.0, -3.8),
        pt(-2.6, -0.6),
        pt(0.6, 2.6),
        pt(3.8, 4.0),
        pt(5.8, 2.4),
        pt(7.2, 1.6),
        pt(8.8, 2.2),
        pt(9.6, 3.6),
        pt(11.2, 6.6),
        pt(11.6, 8.6),
        pt(9.6, 10.6),
        pt(8.4, 9.6),
        pt(4.4, 11.8),
        pt(-1.6, 9.8),
        pt(-5.6, 5.6),
        pt(-9.8, 1.6),
        pt(-11.8, -4.4),
        pt(-9.6, -8.4),
    )
}

fn slack_drop(x: f64, y: f64, size: f64, sharp_corner: u8) -> String {
    let round = size * 0.48;
    let sharp = 1.5;
    let r = |corner: u8| if corner == sharp_corner { sharp } else { round };
    let (top_left, top_right, bottom_right, bottom_left) = (r(0), r(1), r(2), r(3));
    let (x1, y1) = (x + size, y + size);
    format!(
        "M{} {}L{} {}A{} {} 0 0 1 {} {}L{} {}A{} {} 0 0 1 {} {}L{} {}A{} {} 0 0 1 {} {}L{} {}A{} {} 0 0 1 {} {}Z",
        f2(x + top_left),
        f2(y),
        f2(x1 - top_right),
        f2(y),
        f2(top_right),
        f2(top_right),
        f2(x1),
        f2(y + top_right),
        f2(x1),
        f2(y1 - bottom_right),
        f2(bottom_right),
        f2(bottom_right),
        f2(x1 - bottom_right),
        f2(y1),
        f2(x + bottom_left),
        f2(y1),
        f2(bottom_left),
        f2(bottom_left),
        f2(x),
        f2(y1 - bottom_left),
        f2(x),
        f2(y + top_left),
        f2(top_left),
        f2(top_left),
        f2(x + top_left),
        f2(y),
    )
}

fn discord_mascot(tones: &Tones) -> String {
    const BODY: &str = "M19 12.2C23.5 11.4 27.8 11.4 32 11.8C36.2 11.4 40.5 11.4 45 12.2C48.8 12.9 51.8 14.5 53.5 16.5C56.2 22.8 57.6 30.2 57.8 38.4C57.9 42 56.2 45.2 53 47.4C49.4 49.8 45.6 51.2 41.4 52.2C40.5 52.4 39.6 51.9 39.2 51.1L37.8 48.2C35.9 48.7 34 49 32 49C30 49 28.1 48.7 26.2 48.2L24.8 51.1C24.4 51.9 23.5 52.4 22.6 52.2C18.4 51.2 14.6 49.8 11 47.4C7.8 45.2 6.1 42 6.2 38.4C6.4 30.2 7.8 22.8 10.5 16.5C12.2 14.5 15.2 12.9 19 12.2Z";
    let shadow = ground_shadow("dc", 32.0, 54.5, 21.0, 2.0, 0.22);
    let shell = satin_shape("dc", BODY, &tones.light, &tones.deep, &tones.ink);
    let eye_grad = vgrad("dce", "#ffffff", &tones.pale);
    let ink = &tones.ink;
    format!(
        r#"{shadow}{shell}{eye_grad}<path d="M18.8 43.2C23.0 45.4 27.4 46.4 32 46.4C36.6 46.4 41.0 45.4 45.2 43.2" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="1.6" stroke-linecap="round"/><g fill="{ink}" opacity="0.24" transform="translate(0 1.2)"><ellipse cx="23.2" cy="34.2" rx="4.4" ry="5.1"/><ellipse cx="40.8" cy="34.2" rx="4.4" ry="5.1"/></g><ellipse cx="23.2" cy="34.2" rx="4.4" ry="5.1" fill="url(#dce)"/><ellipse cx="40.8" cy="34.2" rx="4.4" ry="5.1" fill="url(#dce)"/>"#
    )
}

fn vesktop() -> String {
    const V_SHAPE: &str = concat!(
        "M14 13H19.5V27H22V31.5H26V27H28.5V13H34V28.5H31V33.5H28V38.5",
        "H20V33.5H17V28.5H14Z",
    );
    const C_CURVE: &str = concat!(
        "M33 24.5H46V27.5H50V33H43.5V30.5H35.5V44.5H43.5V42H50V47.5",
        "H46V50.5H33V47.5H29V27.5H33Z",
    );
    let pink = Tones::app("pink");
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let green = Tones::app("green");
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let shadow = ground_shadow("vk", 32.0, 58.6, 20.5, 1.9, 0.22);
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let rim = inner_top_rim("vkr", &card, "#ffffff", 0.40, 1.6, None);
    let contour = subtle_contour_stroke("vkk", &card, gr::INK, 0.12, 0.30, 0.75, None);
    let sheen = format!(
        r##"<defs><clipPath id="vkc"><path d="{card}"/></clipPath><linearGradient id="vks" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.16"/><stop offset="48%" stop-color="#ffffff" stop-opacity="0"/><stop offset="100%" stop-color="{ink}" stop-opacity="0.16"/></linearGradient></defs>"##,
        ink = gr::INK,
    );
    let white_grad = vgrad("vkv", "#ffffff", gr::HI);
    let rose_grad = vgrad("vkp", &pink.pale, &pink.fold);
    let bands = [
        (6.0, 8.9, pink.light.as_str()),
        (14.7, 8.9, orange.light.as_str()),
        (23.3, 8.9, amber.light.as_str()),
        (32.0, 8.9, green.light.as_str()),
        (40.7, 8.9, blue.light.as_str()),
        (49.3, 8.7, violet.light.as_str()),
    ];
    let mut stripes = String::new();
    for (top_y, height, color) in bands {
        let _ = write!(
            stripes,
            r#"<path d="M6 {}h52v{}h-52z" fill="{color}"/>"#,
            f2(top_y),
            f2(height),
        );
    }
    format!(
        r#"{sheen}{white_grad}{rose_grad}{shadow}<g clip-path="url(#vkc)">{stripes}<path d="{card}" fill="url(#vks)"/></g>{rim}{contour}<g opacity="0.24" transform="translate(0 1.5)"><path d="{V_SHAPE}" fill="{ink}" stroke="{ink}" stroke-width="5" stroke-linejoin="round"/><path d="{C_CURVE}" fill="{ink}" stroke="{ink}" stroke-width="5" stroke-linejoin="round"/></g><path d="{V_SHAPE}" fill="none" stroke="{ink}" stroke-width="5" stroke-linejoin="round"/><path d="{V_SHAPE}" fill="url(#vkv)"/><path d="{C_CURVE}" fill="{ink}" opacity="0.20" transform="translate(-0.8 1.0)"/><path d="{C_CURVE}" fill="none" stroke="{ink}" stroke-width="5" stroke-linejoin="round"/><path d="{C_CURVE}" fill="url(#vkp)"/>"#,
        ink = gr::INK,
    )
}

fn telegram() -> String {
    const PLANE: &str = "M14.4 31.4L46.6 19.2C47.5 18.8 48.4 19.6 48.2 20.6L42.8 45.4C42.5 46.5 41.2 46.9 40.3 46.2L31.4 39.8L26.8 44.0C26.2 44.5 25.3 44.1 25.3 43.3L25.8 36.0L14.5 32.8C13.6 32.5 13.5 31.7 14.4 31.4Z";
    const FOLD: &str =
        "M43.0 22.8L25.8 36.0L25.4 43.2C25.4 43.8 26.1 44.1 26.6 43.7L31.4 39.8L28.8 37.8Z";
    const CREASE: &str = "M25.8 36.0L31.4 39.8L26.0 43.7Z";
    let blue = Tones::app("blue");
    let shadow = ground_shadow("tg", 32.0, 58.5, 19.0, 2.0, 0.22);
    let disc = circ(32.0, 32.0, 25.5);
    let body = satin_shape("tg", &disc, &blue.light, &blue.deep, &blue.ink);
    let wing_grad = vgrad("tgw", "#ffffff", &blue.pale);
    let fold_grad = vgrad("tgf", &blue.fold, &blue.light);
    let (ink, base) = (&blue.ink, &blue.base);
    format!(
        r##"{shadow}{body}{wing_grad}{fold_grad}<path d="{PLANE}" fill="{ink}" opacity="0.24" transform="translate(0 1.4)"/><path d="{PLANE}" fill="url(#tgw)"/><path d="{FOLD}" fill="url(#tgf)"/><path d="{CREASE}" fill="{base}" opacity="0.52"/><path d="M26.2 35.8L42.8 23.0" fill="none" stroke="#ffffff" stroke-opacity="0.65" stroke-width="0.9" stroke-linecap="round"/>"##
    )
}

fn signal_desktop() -> String {
    let blue = Tones::app("blue");
    let shadow = ground_shadow("sg", 32.0, 58.5, 19.0, 2.0, 0.22);
    let mut halo = String::new();
    for step in 0..9 {
        let start = 158.0 + f64::from(step) * 37.0;
        let _ = write!(
            halo,
            "{}",
            arc_band(32.0, 32.0, 24.1, 2.5, start, start + 22.0)
        );
    }
    let halo_grad = vgrad("sgh", &blue.light, &blue.base);
    let halo_contour = subtle_contour_stroke("sgh", &halo, &blue.ink, 0.08, 0.24, 0.6, None);
    let bubble = round_bubble(32.0, 32.0, 18.8, (14.4, 49.6), 154.0, 116.0);
    let bubble_svg = satin_shape("sgb", &bubble, &blue.light, &blue.deep, &blue.ink);
    let gloss = arc_band(32.0, 32.0, 14.5, 1.8, 206.0, 262.0);
    format!(
        r##"{shadow}{halo_grad}<path d="{halo}" fill="url(#sgh)"/>{halo_contour}{bubble_svg}<path d="{gloss}" fill="#ffffff" opacity="0.24"/>"##
    )
}

fn element_desktop() -> String {
    const ARCS: &str = concat!(
        "M23.3 28.5A12.2 12.2 0 0 1 35.5 16.3",
        "M35.5 23.3A12.2 12.2 0 0 1 47.7 35.5",
        "M40.7 35.5A12.2 12.2 0 0 1 28.5 47.7",
        "M28.5 40.7A12.2 12.2 0 0 1 16.3 28.5",
    );
    let green = Tones::app("green");
    let shadow = ground_shadow("el", 32.0, 58.5, 19.0, 2.0, 0.22);
    let disc = circ(32.0, 32.0, 25.5);
    let body = satin_shape("el", &disc, &green.light, &green.deep, &green.ink);
    let arm_grad = vgrad("ela", "#ffffff", &green.pale);
    let ink = &green.ink;
    format!(
        r#"{shadow}{body}{arm_grad}<path d="{ARCS}" fill="none" stroke="{ink}" stroke-opacity="0.24" stroke-width="3.6" stroke-linecap="round" transform="translate(0 1.2)"/><path d="{ARCS}" fill="none" stroke="url(#ela)" stroke-width="3.6" stroke-linecap="round"/>"#
    )
}

fn slack() -> String {
    let blue = Tones::app("blue");
    let green = Tones::app("green");
    let amber = Tones::app("amber");
    let pink = Tones::app("pink");
    let shadow = ground_shadow("sl", 32.0, 58.0, 19.0, 2.0, 0.20);
    let parts = [
        ("sb1", rr(8.5, 20.8, 21.9, 9.6, 4.8), &blue),
        ("sb2", slack_drop(20.8, 8.5, 9.6, 2), &blue),
        ("sg1", rr(33.6, 8.5, 9.6, 21.9, 4.8), &green),
        ("sg2", slack_drop(45.9, 20.8, 9.6, 3), &green),
        ("sa1", rr(33.6, 33.6, 21.9, 9.6, 4.8), &amber),
        ("sa2", slack_drop(33.6, 45.9, 9.6, 0), &amber),
        ("sp1", rr(20.8, 33.6, 9.6, 21.9, 4.8), &pink),
        ("sp2", slack_drop(8.5, 33.6, 9.6, 1), &pink),
    ];
    let mut body = String::new();
    for (id, path, tones) in parts {
        body.push_str(&satin_shape(
            id,
            &path,
            &tones.light,
            &tones.deep,
            &tones.ink,
        ));
    }
    format!(r#"{shadow}<g transform="translate(32 32) scale(1.06) translate(-32 -32)">{body}</g>"#)
}

const TB_BACK_WING: &str = concat!(
    "M10.4 39.2",
    "C8.4 31.8 9.6 22.8 14.0 16.2",
    "C15.6 13.8 17.2 12.2 18.8 11.4",
    "C20.2 14.8 21.4 19.6 21.6 24.8",
    "C21.8 30.4 21.4 36.2 23.0 41.0",
    "C18.2 42.4 13.0 41.8 10.4 39.2Z",
);

const TB_BACK_SHEEN: &str = concat!(
    "M10.8 35.4",
    "C9.6 28.8 11.2 21.6 14.8 16.4",
    "C16.0 14.4 17.2 13.0 18.6 12.0",
    "C17.6 15.6 16.6 20.0 16.4 25.4",
    "C16.0 30.2 14.6 34.0 10.8 35.4Z",
);

const TB_BIRD: &str = concat!(
    "M18.8 26.4",
    "C18.4 21.4 20.8 17.2 24.2 14.2",
    "C27.0 11.8 30.0 9.4 34.0 8.2",
    "C38.6 7.2 43.8 7.4 48.2 9.0",
    "C49.8 9.6 51.0 10.4 52.0 11.2",
    "C49.2 11.6 47.2 12.4 45.8 13.4",
    "C49.0 13.6 51.8 14.8 53.6 16.8",
    "C51.2 17.0 49.4 17.6 48.0 18.6",
    "C53.6 22.4 56.4 28.6 56.4 35.4",
    "C56.4 47.0 46.2 56.4 32.4 56.4",
    "C19.2 56.4 8.4 47.6 7.4 35.4",
    "C7.0 30.2 7.8 25.0 9.6 21.0",
    "C10.8 24.4 12.0 27.4 13.2 29.6",
    "C13.8 26.4 14.6 23.4 15.8 21.2",
    "C16.4 26.8 17.4 32.8 20.0 37.8",
    "C22.8 43.2 28.6 46.0 35.2 45.6",
    "C32.4 44.6 30.4 43.2 29.2 41.4",
    "C34.4 42.0 39.6 40.4 42.4 36.6",
    "C45.0 33.2 45.2 28.8 42.8 25.0",
    "C40.2 21.6 35.2 20.4 29.8 21.2",
    "C25.2 21.8 21.2 23.8 18.8 26.4Z",
);

const TB_RIBBON: &str = concat!(
    "M8.6 40.6",
    "C12.6 49.2 22.0 53.4 33.0 53.0",
    "C44.2 52.6 52.8 44.8 54.6 33.4",
    "C55.2 29.0 54.4 24.6 52.2 21.0",
    "C55.0 25.0 56.4 29.8 56.4 35.4",
    "C56.4 47.0 46.2 56.4 32.4 56.4",
    "C20.4 56.4 10.8 49.6 8.6 40.6Z",
);

const TB_WING_HI: &str = concat!(
    "M9.6 21.0",
    "C10.8 24.4 12.0 27.4 13.2 29.6",
    "C13.8 26.4 14.6 23.4 15.8 21.2",
    "C16.4 26.8 17.4 32.8 20.0 37.8",
    "C22.8 43.2 28.6 46.0 35.2 45.6",
    "C30.8 48.8 23.8 49.0 17.8 45.0",
    "C12.2 41.2 9.4 34.6 9.2 27.2",
    "C9.2 24.8 9.4 22.8 9.6 21.0Z",
);

const TB_CROWN_HI: &str = concat!(
    "M19.2 25.0",
    "C19.6 20.6 21.8 17.0 24.8 14.4",
    "C27.4 12.0 30.2 9.6 34.2 8.4",
    "C38.6 7.4 43.6 7.6 47.8 9.2",
    "C49.2 9.8 50.4 10.4 51.2 11.0",
    "C46.4 11.0 41.8 11.8 38.0 13.4",
    "C32.4 13.0 25.4 16.2 19.2 25.0Z",
);

const TB_WINGLET_HI: &str = concat!(
    "M29.2 41.4",
    "C34.4 42.0 39.6 40.4 42.4 36.6",
    "C40.4 41.0 36.2 43.2 31.6 43.2",
    "C30.4 42.6 29.6 42.0 29.2 41.4Z",
);

const TB_EYE: &str = concat!(
    "M29.8 15.2",
    "C30.4 13.4 32.4 12.8 34.0 13.6",
    "C34.6 14.4 34.2 16.0 32.8 16.4",
    "C31.4 16.8 30.0 16.2 29.8 15.2Z",
);

fn thunderbird() -> String {
    let blue = Tones::app("blue");
    let shadow = ground_shadow("tb", 32.0, 58.2, 19.0, 2.0, 0.22);
    let env = rr(18.6, 20.8, 27.0, 24.8, 8.8);
    let back_grad = vgrad("tbbw", &blue.base, &blue.deep);
    let back_rim = inner_top_rim("tbbw", TB_BACK_WING, &blue.pale, 0.36, 1.2, None);
    let back_out = subtle_contour_stroke("tbbw", TB_BACK_WING, &blue.ink, 0.10, 0.28, 0.7, None);
    let env_grad = vgrad("tbenv", "#ffffff", &blue.pale);
    let bird_grad = vgrad3("tbb", &blue.light, &blue.base, &blue.deep);
    let ribbon_grad = dgrad("tbr", &blue.base, &blue.deep);
    let wing_grad = dgrad("tbw", &blue.pale, &blue.light);
    let crown_grad = vgrad("tbc", "#ffffff", &blue.pale);
    let bird_rim = inner_top_rim("tbb", TB_BIRD, "#ffffff", 0.48, 1.4, None);
    let bird_out = subtle_contour_stroke("tbb", TB_BIRD, &blue.ink, 0.10, 0.28, 0.75, None);
    let (ink, deep, base, light) = (&blue.ink, &blue.deep, &blue.base, &blue.light);
    format!(
        r##"<defs><clipPath id="tbbwc"><path d="{TB_BACK_WING}"/></clipPath><clipPath id="tbec"><path d="{env}"/></clipPath><clipPath id="tbbc"><path d="{TB_BIRD}"/></clipPath></defs>{shadow}{back_grad}{env_grad}{bird_grad}{ribbon_grad}{wing_grad}{crown_grad}<path d="{TB_BACK_WING}" fill="url(#tbbw)"/><g clip-path="url(#tbbwc)"><path d="{TB_BACK_SHEEN}" fill="{light}" opacity="0.48"/><path d="{env}" fill="{ink}" opacity="0.18" transform="translate(-0.8 0.4)"/><path d="{TB_BIRD}" fill="{ink}" opacity="0.28" transform="translate(0.8 -0.4)"/></g>{back_rim}{back_out}<g clip-path="url(#tbec)"><path d="{env}" fill="url(#tbenv)"/><path d="M20.2 42.8L28.4 32.4M43.4 42.8L35.2 32.4" fill="none" stroke="{light}" stroke-opacity="0.60" stroke-width="1.15" stroke-linecap="round"/><path d="M19.0 24.4L30.6 34.8Q31.8 35.8 33.0 34.8L44.6 24.4" fill="none" stroke="{ink}" stroke-opacity="0.13" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" transform="translate(0 1.0)"/><path d="M18.6 20.8L45.6 20.8L44.6 24.0L33.0 34.4Q31.8 35.4 30.6 34.4L19.0 24.0Z" fill="#ffffff" opacity="0.98"/><path d="M19.0 24.0L30.6 34.4Q31.8 35.4 33.0 34.4L44.6 24.0" fill="none" stroke="{base}" stroke-opacity="0.92" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="{TB_BIRD}" fill="{ink}" opacity="0.18" transform="translate(0.4 0.8)"/></g><path d="{TB_BIRD}" fill="url(#tbb)"/><g clip-path="url(#tbbc)"><path d="{TB_RIBBON}" fill="url(#tbr)" opacity="0.62"/><path d="{TB_WING_HI}" fill="url(#tbw)" opacity="0.62"/><path d="{TB_CROWN_HI}" fill="url(#tbc)" opacity="0.42"/><path d="{TB_WINGLET_HI}" fill="#ffffff" opacity="0.28"/></g>{bird_rim}{bird_out}<path d="{TB_EYE}" fill="{deep}" opacity="0.24" transform="translate(0 0.4)"/><path d="{TB_EYE}" fill="{ink}"/><circle cx="31.5" cy="14.3" r="0.6" fill="#ffffff" opacity="0.96"/>"##
    )
}

const BB_PHOENIX: &str = concat!(
    "M32.0 52.8",
    "C30.0 49.8 29.0 47.4 28.6 45.0",
    "C26.8 47.4 24.2 48.8 21.0 49.0",
    "C22.8 47.4 24.2 45.4 24.8 43.2",
    "C16.0 42.2 10.6 35.4 10.8 26.8",
    "C11.0 21.0 13.6 16.0 17.6 13.4",
    "C16.4 17.8 16.4 22.0 17.4 25.8",
    "C17.8 22.2 19.0 19.0 20.6 17.2",
    "C19.6 21.4 19.8 25.6 21.4 29.4",
    "C21.4 26.8 22.0 24.6 23.0 23.0",
    "C23.0 27.6 24.4 31.2 27.4 33.4",
    "C26.4 29.2 26.6 24.6 28.4 20.4",
    "C26.8 19.2 25.8 17.4 25.4 15.4",
    "C27.2 16.0 28.6 16.8 29.8 18.0",
    "C29.0 16.0 29.0 14.2 29.8 12.6",
    "C31.6 14.4 33.0 16.2 33.8 18.2",
    "C35.2 18.6 36.4 19.2 37.6 20.4",
    "C36.0 20.6 34.8 21.2 34.0 22.0",
    "C35.4 25.4 36.2 29.4 36.6 33.4",
    "C39.6 31.2 41.0 27.6 41.0 23.0",
    "C42.0 24.6 42.6 26.8 42.6 29.4",
    "C44.2 25.6 44.4 21.4 43.4 17.2",
    "C45.0 19.0 46.2 22.2 46.6 25.8",
    "C47.6 22.0 47.6 17.8 46.4 13.4",
    "C50.4 16.0 53.0 21.0 53.2 26.8",
    "C53.4 35.4 48.0 42.2 39.2 43.2",
    "C39.8 45.4 41.2 47.4 43.0 49.0",
    "C39.8 48.8 37.2 47.4 35.4 45.0",
    "C35.0 47.4 34.0 49.8 32.0 52.8Z",
);

const BB_CORE_GLOW: &str = concat!(
    "M32.0 46.6",
    "C27.2 44.4 21.2 40.6 17.6 34.0",
    "C15.8 30.6 15.2 26.4 16.0 22.2",
    "C17.8 28.4 21.6 34.2 27.8 36.6",
    "C29.2 34.4 30.0 30.6 30.4 26.4",
    "C31.4 29.4 32.8 33.8 36.2 36.6",
    "C42.4 34.2 46.2 28.4 48.0 22.2",
    "C48.8 26.4 48.2 30.6 46.4 34.0",
    "C42.8 40.6 36.8 44.4 32.0 46.6Z",
);

fn betterbird() -> String {
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let shadow = ground_shadow("bb", 32.0, 58.5, 19.0, 2.0, 0.22);
    let medallion = circ(32.0, 32.0, 25.5);
    let dish = circ(32.0, 32.0, 22.4);
    let silver = silver_metal("bbm");
    let med_rim = inner_top_rim("bbm", &medallion, "#ffffff", 0.48, 1.5, None);
    let med_contour = subtle_contour_stroke("bbm", &medallion, gr::INK, 0.12, 0.30, 0.75, None);
    let dish_grad = vgrad("bbd", "#ffffff", gr::HI);
    let phoenix_grad = vgrad3("bbf", &amber.light, &orange.light, &orange.base);
    let phoenix_rim = inner_top_rim("bbf", BB_PHOENIX, "#ffffff", 0.34, 1.2, None);
    let phoenix_contour =
        subtle_contour_stroke("bbf", BB_PHOENIX, &orange.ink, 0.10, 0.28, 0.7, None);
    let glow_grad = vgrad("bbg", &amber.pale, &amber.light);
    let (gr_ink, gr_deep, orange_ink) = (gr::INK, gr::DEEP, &orange.ink);
    format!(
        r#"<defs><clipPath id="bbmc"><path d="{medallion}"/></clipPath><clipPath id="bbfc"><path d="{BB_PHOENIX}"/></clipPath></defs>{shadow}{silver}{dish_grad}{phoenix_grad}{glow_grad}<path d="{medallion}" fill="url(#bbm)"/>{med_rim}<path d="{dish}" fill="url(#bbd)" opacity="0.65"/><path d="{dish}" fill="none" stroke="{gr_deep}" stroke-opacity="0.22" stroke-width="0.9"/>{med_contour}<g transform="translate(32 32) scale(0.84) translate(-32 -32)"><path d="{BB_PHOENIX}" fill="{gr_ink}" opacity="0.20" transform="translate(0 1.4)"/><g clip-path="url(#bbfc)"><path d="{BB_PHOENIX}" fill="url(#bbf)"/><path d="{BB_CORE_GLOW}" fill="url(#bbg)" opacity="0.56"/></g>{phoenix_rim}{phoenix_contour}<circle cx="33.2" cy="19.2" r="0.9" fill="{orange_ink}"/></g>"#
    )
}

fn internet_mail() -> String {
    const FLAP: &str =
        "M6 15.6C6 13.4 7.7 12 9.8 12H54.2C56.3 12 58 13.4 58 15.6L33.8 35.2Q32 36.7 30.2 35.2Z";
    let blue = Tones::app("blue");
    let shadow = ground_shadow("im", 32.0, 55.2, 23.0, 2.0, 0.22);
    let env = rr(6.0, 12.0, 52.0, 40.0, 6.0);
    let sheet = rr(11.5, 15.8, 41.0, 23.0, 3.0);
    let env_grad = vgrad("ime", &blue.light, &blue.deep);
    let sheet_grad = vgrad("ims", "#ffffff", &blue.page);
    let flap_grad = vgrad("imf", "#ffffff", &blue.pale);
    let rim = inner_top_rim("im", &env, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("im", &env, &blue.ink, 0.10, 0.28, 0.75, None);
    let (ink, deep, fold) = (&blue.ink, &blue.deep, &blue.fold);
    format!(
        r#"<defs><clipPath id="imc"><path d="{env}"/></clipPath></defs>{shadow}{env_grad}{sheet_grad}{flap_grad}<g clip-path="url(#imc)"><path d="{env}" fill="url(#ime)"/><path d="M6 52L27.5 31.5H36.5L58 52Z" fill="{deep}" opacity="0.34"/><path d="{sheet}" fill="url(#ims)"/><path d="{}" fill="{fold}" opacity="0.72"/><path d="{FLAP}" fill="{ink}" opacity="0.25" transform="translate(0 2.0)"/><path d="{FLAP}" fill="url(#imf)"/></g>{rim}{contour}"#,
        rr(17.0, 20.5, 22.0, 2.4, 1.2)
    )
}

const PM_OUTER: &str = concat!(
    "M6.5 12.2C6.5 10.2 8.6 9.2 10.2 10.5",
    "L32.0 28.6L53.8 10.5C55.4 9.2 57.5 10.2 57.5 12.2",
    "V46.6C57.5 50.8 54.2 54.0 50.0 54.0",
    "H14.0C9.8 54.0 6.5 50.8 6.5 46.6Z",
);
const PM_PILLAR: &str = "M45.0 17.8L57.5 9.8V54.0H45.0Z";
const PM_FOLD: &str = "M6.5 10.0L32.0 28.6L26.8 33.2Q25.0 34.8 23.2 33.2L6.5 19.6Z";

fn proton_mail() -> String {
    let violet = Tones::app("violet");
    let shadow = ground_shadow("pm", 32.0, 56.0, 22.0, 2.0, 0.22);
    let body_grad = vgrad("pmb", &violet.light, &violet.base);
    let pillar_grad = vgrad("pmp", &violet.pale, &violet.light);
    let fold_grad = vgrad("pmf", &violet.pale, &violet.light);
    let rim = inner_top_rim("pm", PM_OUTER, "#ffffff", 0.24, 1.2, None);
    let contour = subtle_contour_stroke("pm", PM_OUTER, &violet.ink, 0.10, 0.26, 0.75, None);
    format!(
        r#"<defs><clipPath id="pmc"><path d="{PM_OUTER}"/></clipPath></defs>{shadow}{body_grad}{pillar_grad}{fold_grad}<g clip-path="url(#pmc)"><path d="{PM_OUTER}" fill="url(#pmb)"/><path d="{PM_FOLD}" fill="url(#pmf)"/><path d="{PM_PILLAR}" fill="url(#pmp)"/></g>{rim}{contour}"#
    )
}

fn zoom() -> String {
    let blue = Tones::app("blue");
    let shadow = ground_shadow("zm", 32.0, 52.5, 22.0, 2.0, 0.22);
    let body = rr(6.0, 15.0, 34.0, 34.0, 8.5);
    let hood = rounded_poly(
        &[(41.8, 25.0), (57.8, 17.5), (57.8, 46.5), (41.8, 39.0)],
        3.2,
    );
    let body_svg = satin_shape("zmb", &body, &blue.light, &blue.deep, &blue.ink);
    let hood_svg = satin_shape("zmh", &hood, &blue.fold, &blue.base, &blue.ink);
    let lens_ring = circ(23.0, 32.0, 8.4);
    let lens_core = circ(23.0, 32.0, 5.2);
    let ring_grad = vgrad("zmr", "#ffffff", &blue.pale);
    let (ink, deep) = (&blue.ink, &blue.deep);
    format!(
        r##"{shadow}{hood_svg}{body_svg}{ring_grad}<path d="{lens_ring}" fill="{ink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{lens_ring}" fill="url(#zmr)" opacity="0.88"/><path d="{lens_core}" fill="{deep}" opacity="0.55"/><circle cx="20.6" cy="29.6" r="1.8" fill="#ffffff" opacity="0.65"/>"##
    )
}

fn teams_for_linux() -> String {
    let violet = Tones::app("violet");
    let teal = Tones::app("teal");
    let shadow = ground_shadow("tm", 32.0, 54.5, 22.0, 2.0, 0.22);
    let back_head = circ(49.8, 21.6, 5.2);
    let back_body = rr(42.2, 28.2, 15.8, 19.2, 6.2);
    let mid_head = circ(35.0, 18.6, 7.0);
    let mid_body = rr(22.6, 27.2, 24.8, 25.4, 9.2);
    let card = rr(6.0, 16.0, 26.0, 26.0, 5.0);
    let t_top = rr(12.0, 21.7, 14.0, 3.6, 1.2);
    let t_stem = rr(17.2, 23.5, 3.6, 12.8, 1.2);
    let t_grad = vgrad("tmt", "#ffffff", &violet.pale);
    let (violet_ink, teal_ink) = (&violet.ink, &teal.ink);
    let back = satin_shape("tmb1", &back_head, &teal.light, &teal.deep, teal_ink)
        + &satin_shape("tmb2", &back_body, &teal.light, &teal.deep, teal_ink);
    let mid = satin_shape("tmm1", &mid_head, &violet.light, &violet.base, violet_ink)
        + &satin_shape("tmm2", &mid_body, &violet.light, &violet.deep, violet_ink);
    let front = satin_shape("tmc", &card, &violet.base, violet_ink, violet_ink);
    format!(
        r#"<defs><clipPath id="tmcb"><path d="{back_body}"/></clipPath><clipPath id="tmcm"><path d="{mid_head}{mid_body}"/></clipPath></defs>{shadow}{back}<g clip-path="url(#tmcb)"><path d="{mid_body}" fill="{teal_ink}" opacity="0.22" transform="translate(1.6 1.0)"/></g>{mid}<g clip-path="url(#tmcm)"><path d="{card}" fill="{violet_ink}" opacity="0.30" transform="translate(1.8 1.6)"/></g>{front}{t_grad}<path d="{t_top}{t_stem}" fill="{violet_ink}" opacity="0.26" transform="translate(0 1.0)"/><path d="{t_top}{t_stem}" fill="url(#tmt)"/>"#
    )
}

fn whatsapp() -> String {
    let green = Tones::app("green");
    let shadow = ground_shadow("wa", 32.0, 58.5, 19.0, 2.0, 0.22);
    let bubble = round_bubble(32.5, 31.5, 24.2, (8.0, 56.0), 154.0, 116.0);
    let body = satin_shape("wa", &bubble, &green.light, &green.deep, &green.ink);
    let inner_ring = round_bubble(32.5, 31.5, 20.2, (12.2, 51.8), 154.0, 116.0);
    let phone = handset_path(32.8, 31.4, 1.05);
    let phone_grad = vgrad("wap", "#ffffff", &green.pale);
    let ink = &green.ink;
    format!(
        r##"{shadow}{body}{phone_grad}<path d="{inner_ring}" fill="none" stroke="#ffffff" stroke-opacity="0.24" stroke-width="1.3"/><path d="{phone}" fill="{ink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{phone}" fill="url(#wap)"/>"##
    )
}

fn viber() -> String {
    const BUBBLE: &str = concat!(
        "M32.0 6.8C47.8 6.8 55.6 13.0 55.6 28.0",
        "C55.6 42.6 48.0 49.0 32.0 49.0H28.8",
        "L19.4 56.8C18.4 57.6 17.2 56.8 17.4 55.5L18.4 48.2",
        "C11.4 46.2 8.4 40.0 8.4 28.0",
        "C8.4 13.0 16.2 6.8 32.0 6.8Z",
    );
    let violet = Tones::app("violet");
    let shadow = ground_shadow("vb", 32.0, 58.4, 17.5, 2.0, 0.22);
    let body = vgrad3("vb", &violet.light, &violet.base, &violet.deep)
        + &format!(r#"<path d="{BUBBLE}" fill="url(#vb)"/>"#)
        + &inner_top_rim("vb", BUBBLE, "#ffffff", 0.38, 1.5, None)
        + &subtle_contour_stroke("vb", BUBBLE, &violet.ink, 0.10, 0.28, 0.75, None);
    let phone = handset_path(30.4, 29.2, 1.08);
    let w1 = arc_band(34.2, 25.4, 7.6, 2.4, 276.0, 354.0);
    let w2 = arc_band(34.2, 25.4, 12.6, 2.4, 274.0, 356.0);
    let glyph_grad = vgrad("vbg", "#ffffff", &violet.pale);
    let ink = &violet.ink;
    format!(
        r#"{shadow}{body}{glyph_grad}<path d="{phone}{w1}{w2}" fill="{ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{phone}{w1}{w2}" fill="url(#vbg)"/>"#
    )
}

fn hexchat() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let shadow = ground_shadow("hx", 32.0, 56.5, 19.0, 2.0, 0.22);
    let hex_pts = |radius: f64| {
        [
            on_circle(32.0, 32.0, radius, 0.0),
            on_circle(32.0, 32.0, radius, 60.0),
            on_circle(32.0, 32.0, radius, 120.0),
            on_circle(32.0, 32.0, radius, 180.0),
            on_circle(32.0, 32.0, radius, 240.0),
            on_circle(32.0, 32.0, radius, 300.0),
        ]
    };
    let outer_hex = rounded_poly(&hex_pts(25.2), 3.8);
    let inner_hex = rounded_poly(&hex_pts(18.2), 2.2);
    let diagonal = |deg: f64| {
        let head = on_circle(32.0, 32.0, 21.2, deg);
        let tail = on_circle(32.0, 32.0, 21.2, deg + 180.0);
        capsule(head.0, head.1, tail.0, tail.1, 6.4)
    };
    let back_bar = diagonal(-120.0);
    let front_bar = diagonal(-60.0);
    let plate_grad = vgrad("hxp", "#ffffff", &amber.pale);
    let frame_grad = vgrad3("hxo", &amber.light, &orange.light, &orange.base);
    let gloss_grad = vgrad("hxf", &amber.pale, &orange.light);
    let ring_rim = inner_top_rim("hxr", &outer_hex, "#ffffff", 0.40, 1.5, None);
    let ring_contour =
        subtle_contour_stroke("hxr", &outer_hex, &orange.deep, 0.10, 0.28, 0.75, None);
    let (base, deep) = (&orange.base, &orange.deep);
    format!(
        r#"<defs><clipPath id="hxco"><path d="{outer_hex}"/></clipPath><clipPath id="hxci"><path d="{inner_hex}"/></clipPath></defs>{shadow}{plate_grad}{frame_grad}{gloss_grad}<path d="{inner_hex}" fill="url(#hxp)"/><g clip-path="url(#hxci)"><path d="{back_bar}{front_bar}" fill="{deep}" opacity="0.16" transform="translate(0 1.0)"/><path d="{inner_hex}" fill="none" stroke="{base}" stroke-opacity="0.18" stroke-width="1.6" transform="translate(0 0.8)"/></g><g clip-path="url(#hxco)"><path d="{back_bar}{front_bar}" fill="url(#hxo)"/><path d="{front_bar}" fill="url(#hxf)" opacity="0.26"/></g><path d="{outer_hex}{inner_hex}" fill="url(#hxo)" fill-rule="evenodd"/>{ring_rim}{ring_contour}"#
    )
}

fn fractal() -> String {
    const BUBBLE: &str = concat!(
        "M17.0 8.0H47.0",
        "C52.8 8.0 57.0 12.2 57.0 18.0",
        "V39.0",
        "C57.0 44.8 52.8 49.0 47.0 49.0",
        "H27.2L16.4 55.6",
        "C15.2 56.3 13.8 55.3 14.1 54.0",
        "L15.4 48.9",
        "C10.4 48.2 7.0 44.2 7.0 39.0",
        "V18.0",
        "C7.0 12.2 11.2 8.0 17.0 8.0Z",
    );
    const SPIRAL: &str = concat!(
        "M29.8 30.0",
        "A2.2 2.2 0 0 1 34.2 30.0",
        "A5.1 5.1 0 0 1 24.0 30.0",
        "A8.0 8.0 0 0 1 40.0 30.0",
        "A10.9 10.9 0 0 1 18.2 30.0",
        "A13.8 13.8 0 0 1 45.8 30.0",
        "A16.7 16.7 0 0 1 40.9 41.8",
    );
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let shadow = ground_shadow("fr", 32.0, 58.0, 20.5, 2.0, 0.22);
    let grad = dgrad("fr", &teal.light, &blue.base);
    let rim = inner_top_rim("fr", BUBBLE, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("fr", BUBBLE, &blue.ink, 0.10, 0.28, 0.75, None);
    let spiral_grad = vgrad("frs", "#ffffff", &teal.pale);
    let ink = &blue.ink;
    format!(
        r#"{shadow}{grad}<path d="{BUBBLE}" fill="url(#fr)"/>{rim}{contour}{spiral_grad}<path d="{SPIRAL}" fill="none" stroke="{ink}" stroke-opacity="0.26" stroke-width="3.6" stroke-linecap="round" transform="translate(0 1.2)"/><path d="{SPIRAL}" fill="none" stroke="url(#frs)" stroke-width="3.6" stroke-linecap="round"/><circle cx="31.5" cy="30.6" r="1.9" fill="{ink}" opacity="0.22"/><circle cx="31.5" cy="29.8" r="1.9" fill="url(#frs)"/>"#
    )
}

fn mattermost() -> String {
    const PIN: &str = "M46.6 12.6C46.0 18.8 45.2 24.4 42.6 28.0C40.4 31.0 36.2 31.6 33.4 29.4C30.6 27.2 30.2 23.0 32.4 20.0C35.2 16.4 40.6 14.2 46.6 12.6Z";
    let blue = Tones::app("blue");
    let shadow = ground_shadow("mm", 32.0, 58.5, 19.0, 2.0, 0.22);
    let ring = arc_band(32.0, 32.0, 20.6, 8.8, 340.0, 632.0);
    let ring_svg = satin_shape("mmr", &ring, &blue.light, &blue.deep, &blue.ink);
    let pin_svg = satin_shape("mmp", PIN, &blue.pale, &blue.base, &blue.ink);
    format!("{shadow}{ring_svg}{pin_svg}")
}

fn rocketchat() -> String {
    const OUTER: &str = concat!(
        "M57.4 32.0",
        "C57.4 21.8 48.2 15.6 35.6 15.6",
        "C33.0 15.6 30.6 15.8 28.4 16.2",
        "C22.4 12.0 16.0 10.8 10.4 11.4",
        "C9.2 11.6 8.8 12.8 9.5 13.7",
        "C12.2 17.2 14.4 20.6 15.6 24.0",
        "C12.6 26.2 9.8 28.8 7.6 31.2",
        "C7.1 31.7 7.1 32.3 7.6 32.8",
        "C9.8 35.2 12.6 37.8 15.6 40.0",
        "C14.4 43.4 12.2 46.8 9.5 50.3",
        "C8.8 51.2 9.2 52.4 10.4 52.6",
        "C16.0 53.2 22.4 52.0 28.4 47.8",
        "C30.6 48.2 33.0 48.4 35.6 48.4",
        "C48.2 48.4 57.4 42.2 57.4 32.0Z",
    );
    const INNER: &str = concat!(
        "M52.2 32.0",
        "C52.2 24.8 45.2 20.4 35.8 20.4",
        "C28.4 20.4 22.6 23.0 19.8 27.2",
        "C18.2 29.0 16.6 30.4 14.8 31.6",
        "C14.5 31.8 14.5 32.2 14.8 32.4",
        "C16.6 33.6 18.2 35.0 19.8 36.8",
        "C22.6 41.0 28.4 43.6 35.8 43.6",
        "C45.2 43.6 52.2 39.2 52.2 32.0Z",
    );
    let pink = Tones::app("pink");
    let shadow = ground_shadow("rc", 33.0, 56.2, 20.0, 2.0, 0.22);
    let body = satin_shape("rcb", OUTER, &pink.light, &pink.deep, &pink.ink);
    let field_grad = vgrad("rci", "#ffffff", &pink.page);
    let dot_grad = vgrad("rcd", &pink.base, &pink.deep);
    let dots = circ(27.2, 32.0, 2.8) + &circ(35.6, 32.0, 2.8) + &circ(44.0, 32.0, 2.8);
    let ink = &pink.ink;
    format!(
        r#"<defs><clipPath id="rcic"><path d="{INNER}"/></clipPath></defs>{shadow}{body}{field_grad}{dot_grad}<path d="{INNER}" fill="url(#rci)"/><g clip-path="url(#rcic)"><path d="{INNER}" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="1.6"/></g><path d="{dots}" fill="{ink}" opacity="0.18" transform="translate(0 0.9)"/><path d="{dots}" fill="url(#rcd)"/>"#
    )
}

fn zulip() -> String {
    const DIAG: &str = "M37.1 17.0L46.0 17.0L26.9 47.0L18.0 47.0Z";
    const TOP_SHADOW: &str = "M37.1 17.0L32.32 24.5H28.8L33.6 17.0Z";
    const BOT_SHADOW: &str = "M31.68 39.5H35.2L30.4 47.0H26.9Z";
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let shadow = ground_shadow("zl", 32.0, 58.5, 19.0, 2.0, 0.22);
    let disc = circ(32.0, 32.0, 25.5);
    let disc_grad = dgrad("zl", &teal.light, &blue.deep);
    let disc_rim = inner_top_rim("zl", &disc, "#ffffff", 0.34, 1.5, None);
    let disc_contour = subtle_contour_stroke("zl", &disc, &blue.ink, 0.10, 0.28, 0.75, None);
    let z_outer = rounded_poly(
        &[
            (18.0, 17.0),
            (46.0, 17.0),
            (31.68, 39.5),
            (46.0, 39.5),
            (46.0, 47.0),
            (18.0, 47.0),
            (32.32, 24.5),
            (18.0, 24.5),
        ],
        1.6,
    );
    let horiz_grad = vgrad("zlh", "#ffffff", &teal.pale);
    let diag_grad = dgrad("zld", "#ffffff", &blue.pale);
    let ink = &blue.ink;
    format!(
        r##"<defs><clipPath id="zlc"><path d="{z_outer}"/></clipPath><linearGradient id="zls1" x1="1" y1="0" x2="0" y2="0"><stop offset="0%" stop-color="{ink}" stop-opacity="0.24"/><stop offset="100%" stop-color="{ink}" stop-opacity="0"/></linearGradient><linearGradient id="zls2" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{ink}" stop-opacity="0.24"/><stop offset="100%" stop-color="{ink}" stop-opacity="0"/></linearGradient></defs>{shadow}{disc_grad}<path d="{disc}" fill="url(#zl)"/>{disc_rim}{disc_contour}{horiz_grad}{diag_grad}<path d="{z_outer}" fill="{ink}" opacity="0.26" transform="translate(0 1.4)"/><g clip-path="url(#zlc)"><path d="{z_outer}" fill="url(#zlh)"/><path d="{TOP_SHADOW}" fill="url(#zls1)"/><path d="{BOT_SHADOW}" fill="url(#zls2)"/><path d="{DIAG}" fill="url(#zld)"/><path d="M37.1 17.0L32.32 24.5M31.68 39.5L26.9 47.0" fill="none" stroke="#ffffff" stroke-opacity="0.58" stroke-width="0.7"/></g><path d="{z_outer}" fill="none" stroke="{ink}" stroke-opacity="0.14" stroke-width="0.6"/>"##
    )
}

fn mumble() -> String {
    let slate = Tones::app("slate");
    let blue = Tones::app("blue");
    let amber = Tones::app("amber");
    let shadow = ground_shadow("mb", 32.0, 58.5, 18.5, 2.0, 0.22);
    let band = arc_band(32.0, 31.0, 21.2, 5.2, 182.0, 358.0);
    let pad = arc_band(32.0, 31.0, 17.6, 2.4, 200.0, 340.0);
    let left_shell = rr(7.5, 27.5, 10.5, 18.5, 5.2);
    let right_shell = rr(46.0, 27.5, 10.5, 18.5, 5.2);
    let left_pad = rr(15.2, 29.0, 3.8, 15.5, 1.9);
    let right_pad = rr(45.0, 29.0, 3.8, 15.5, 1.9);
    let mic_cap = rr(27.5, 49.6, 10.5, 6.4, 3.2);
    let boom = line(
        "M12.8 43.2C13.6 49.6 19.2 52.8 28.0 52.8",
        &amber.base,
        3.0,
        "round",
    );
    let wave = rr(26.2, 30.8, 2.8, 8.8, 1.4)
        + &rr(30.6, 27.0, 2.8, 16.4, 1.4)
        + &rr(35.0, 30.8, 2.8, 8.8, 1.4);
    let band_svg = satin_shape("mbh", &band, &slate.light, &slate.deep, &slate.ink);
    let shells = satin_shape("mbl", &left_shell, &blue.light, &blue.deep, &blue.ink)
        + &satin_shape("mbr", &right_shell, &blue.light, &blue.deep, &blue.ink);
    let mic_svg = satin_shape("mbm", &mic_cap, &amber.light, &amber.deep, &amber.ink);
    let wave_grad = vgrad("mbw", &amber.light, &amber.base);
    let pad_fill =
        fill(&pad, gr::MID_DARK) + &fill(&left_pad, gr::INK) + &fill(&right_pad, gr::INK);
    format!(
        r#"{shadow}{band_svg}{pad_fill}{boom}{shells}{mic_svg}{wave_grad}<path d="{wave}" fill="url(#mbw)"/>"#
    )
}

fn teamspeak3() -> String {
    const SHIELD: &str = "M32 7.5C40.8 7.5 48.6 9.8 54 12.6C54.6 12.9 55 13.6 55 14.3V31.4C55 43.6 45.2 52.4 33 56.3C32.4 56.5 31.6 56.5 31 56.3C18.8 52.4 9 43.6 9 31.4V14.3C9 13.6 9.4 12.9 10 12.6C15.4 9.8 23.2 7.5 32 7.5Z";
    let blue = Tones::app("blue");
    let slate = Tones::app("slate");
    let shadow = ground_shadow("ts", 32.0, 58.5, 17.5, 2.0, 0.22);
    let body = satin_shape("ts", SHIELD, &blue.base, &slate.ink, &slate.ink);
    let arc = arc_band(32.0, 31.0, 12.6, 3.2, 185.0, 355.0);
    let left_ear = rr(16.6, 29.0, 5.2, 10.6, 2.6);
    let right_ear = rr(42.2, 29.0, 5.2, 10.6, 2.6);
    let mic = circ(32.0, 44.6, 2.8);
    let boom = line(
        "M19.4 38.6C20.2 43.0 24.4 44.6 29.6 44.6",
        &blue.pale,
        2.2,
        "round",
    );
    let glyph_grad = vgrad("tsg", "#ffffff", &blue.pale);
    let ink = &slate.ink;
    format!(
        r#"{shadow}{body}{glyph_grad}<path d="{arc}{left_ear}{right_ear}{mic}" fill="{ink}" opacity="0.28" transform="translate(0 1.2)"/><path d="{arc}{left_ear}{right_ear}{mic}" fill="url(#tsg)"/>{boom}"#
    )
}

fn jami() -> String {
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let shadow = ground_shadow("jm", 32.0, 56.5, 18.0, 2.0, 0.22);
    let arm = |deg: f64| {
        let a = on_circle(32.0, 32.0, 18.5, deg + 180.0);
        let b = on_circle(32.0, 32.0, 18.5, deg);
        capsule(a.0, a.1, b.0, b.1, 11.0)
    };
    let c0 = arm(0.0);
    let c1 = arm(60.0);
    let c2 = arm(120.0);
    let s0 = satin_shape("jm0", &c0, &blue.base, &blue.deep, &blue.ink);
    let s1 = satin_shape("jm1", &c1, &teal.base, &teal.deep, &teal.ink);
    let s2 = satin_shape("jm2", &c2, &blue.light, &blue.base, &blue.ink);
    let ink = &blue.ink;
    format!(
        r#"<defs><clipPath id="jmc0"><path d="{c0}"/></clipPath><clipPath id="jmc1"><path d="{c0}{c1}"/></clipPath></defs>{shadow}{s0}<g clip-path="url(#jmc0)"><path d="{c1}" fill="{ink}" opacity="0.20" transform="translate(0 1.2)"/><path d="{c1}" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="2.4"/></g>{s1}<g clip-path="url(#jmc1)"><path d="{c2}" fill="{ink}" opacity="0.20" transform="translate(0 1.2)"/><path d="{c2}" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="2.4"/></g>{s2}"#
    )
}

fn session_desktop() -> String {
    const S_RIBBON: &str = concat!(
        "M42.6 16.9A3.1 3.1 0 0 1 42.6 23.1",
        "H26.8A2.9 2.9 0 0 0 26.8 28.9",
        "H37.2A9.1 9.1 0 0 1 37.2 47.1",
        "H21.4A3.1 3.1 0 0 1 21.4 40.9",
        "H37.2A2.9 2.9 0 0 0 37.2 35.1",
        "H26.8A9.1 9.1 0 0 1 26.8 16.9Z",
    );
    let green = Tones::app("green");
    let shadow = ground_shadow("ss", 32.0, 58.5, 19.0, 2.0, 0.22);
    let disc = circ(32.0, 32.0, 25.5);
    let bezel = circ(32.0, 32.0, 22.8);
    let body = satin_shape("ss", &disc, gr::MID_DARK, gr::INK, gr::INK);
    let s_grad = vgrad("sss", &green.light, &green.base);
    let s_rim = inner_top_rim("sss", S_RIBBON, &green.pale, 0.42, 1.2, None);
    let s_contour = subtle_contour_stroke("sss", S_RIBBON, &green.ink, 0.12, 0.30, 0.65, None);
    let gr_light = gr::LIGHT;
    format!(
        r##"{shadow}{body}<path d="{bezel}" fill="none" stroke="{gr_light}" stroke-opacity="0.14" stroke-width="0.8"/>{s_grad}<path d="{S_RIBBON}" fill="#000000" opacity="0.34" transform="translate(0 1.4)"/><path d="{S_RIBBON}" fill="url(#sss)"/>{s_rim}{s_contour}"##
    )
}

fn tokodon() -> String {
    const BUBBLE: &str = "M20.5 7.5H43.5C51.2 7.5 56.5 12.8 56.5 20.5V35.5C56.5 43.2 51.2 48.5 43.5 48.5H30.5C24.2 48.5 20.8 51.5 18.2 55.2C17.4 56.3 15.8 55.9 15.8 54.5V48.2C10.5 47 7.5 42.2 7.5 35.5V20.5C7.5 12.8 12.8 7.5 20.5 7.5Z";
    const PILLARS: &str = "M18.6 38.2V25.2C18.6 19.6 22.8 16.4 27.8 16.4C30.4 16.4 31.6 17.6 32 19.0C32.4 17.6 33.6 16.4 36.2 16.4C41.2 16.4 45.4 19.6 45.4 25.2V38.2C45.4 39.6 44.3 40.6 43 40.6C41.6 40.6 40.6 39.6 40.6 38.2V25.6C40.6 22.6 38.8 21.0 36.4 21.0C34.2 21.0 33.6 22.6 33.6 25.0V34.6C33.6 35.8 32.9 36.8 32 36.8C31.1 36.8 30.4 35.8 30.4 34.6V25.0C30.4 22.6 29.8 21.0 27.6 21.0C25.2 21.0 23.4 22.6 23.4 25.6V38.2C23.4 39.6 22.4 40.6 21 40.6C19.7 40.6 18.6 39.6 18.6 38.2Z";
    let violet = Tones::app("violet");
    let shadow = ground_shadow("tk", 32.0, 58.2, 20.0, 2.0, 0.22);
    let body = satin_shape("tk", BUBBLE, &violet.light, &violet.deep, &violet.ink);
    let m_grad = vgrad("tkm", "#ffffff", &violet.pale);
    let ink = &violet.ink;
    format!(
        r#"{shadow}{body}{m_grad}<path d="{PILLARS}" fill="{ink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{PILLARS}" fill="url(#tkm)"/>"#
    )
}

fn ferdium() -> String {
    const MARK: &str = concat!(
        "M13.2 27.4",
        "C13.0 26.4 14.0 25.8 14.8 26.4",
        "C18.2 28.8 20.6 31.6 22.8 32.2",
        "C24.8 32.8 27.4 29.8 30.8 25.8",
        "C31.4 25.0 32.6 25.0 33.2 25.8",
        "C36.6 29.8 39.2 32.8 41.2 32.2",
        "C43.4 31.6 45.8 28.8 49.2 26.4",
        "C50.0 25.8 51.0 26.4 50.8 27.4",
        "C49.2 33.8 45.8 39.6 41.4 39.8",
        "C38.2 40.0 35.4 36.8 32.8 33.6",
        "C32.4 33.1 31.6 33.1 31.2 33.6",
        "C28.6 36.8 25.8 40.0 22.6 39.8",
        "C18.2 39.6 14.8 33.8 13.2 27.4Z",
    );
    let violet = Tones::app("violet");
    let shadow = ground_shadow("fd", 32.0, 58.5, 19.0, 2.0, 0.22);
    let disc = circ(32.0, 32.0, 25.5);
    let disc_grad = vgrad3("fd", &violet.light, &violet.base, &violet.deep);
    let rim = inner_top_rim("fd", &disc, "#ffffff", 0.34, 1.5, None);
    let contour = subtle_contour_stroke("fd", &disc, &violet.ink, 0.10, 0.28, 0.75, None);
    let mark_grad = vgrad("fdm", "#ffffff", &violet.pale);
    let ink = &violet.ink;
    format!(
        r#"{shadow}{disc_grad}<path d="{disc}" fill="url(#fd)"/>{rim}{contour}{mark_grad}<path d="{MARK}" fill="{ink}" opacity="0.26" transform="translate(0 1.4)"/><path d="{MARK}" fill="url(#fdm)"/>"#
    )
}

fn fbmessenger() -> String {
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let shadow = ground_shadow("fm", 32.0, 58.5, 19.0, 2.0, 0.22);
    let bubble = round_bubble(32.0, 30.8, 23.8, (12.2, 55.6), 146.0, 112.0);
    let grad = dgrad("fm", &blue.light, &violet.deep);
    let rim = inner_top_rim("fm", &bubble, "#ffffff", 0.34, 1.5, None);
    let contour = subtle_contour_stroke("fm", &bubble, &violet.ink, 0.10, 0.28, 0.75, None);
    let bolt = rounded_poly(
        &[
            (18.5, 36.8),
            (29.2, 23.8),
            (34.4, 29.2),
            (45.5, 23.2),
            (34.8, 36.2),
            (29.6, 30.8),
        ],
        1.5,
    );
    let bolt_grad = vgrad("fmb", "#ffffff", &blue.pale);
    let ink = &violet.ink;
    format!(
        r#"{shadow}{grad}<path d="{bubble}" fill="url(#fm)"/>{rim}{contour}{bolt_grad}<path d="{bolt}" fill="{ink}" opacity="0.26" transform="translate(0 1.3)"/><path d="{bolt}" fill="url(#fmb)"/>"#
    )
}

fn akregator() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let shadow = ground_shadow("ak", 32.0, 58.2, 20.5, 2.0, 0.22);
    let dot = circ(14.0, 50.0, 6.8);
    let inner = arc_band(14.0, 50.0, 23.0, 7.6, 270.0, 360.0);
    let outer = arc_band(14.0, 50.0, 38.8, 7.8, 270.0, 360.0);
    shadow
        + &satin_shape("ak2", &outer, &amber.light, &orange.deep, &orange.ink)
        + &satin_shape("ak1", &inner, &amber.light, &orange.base, &orange.ink)
        + &satin_shape("ak0", &dot, &amber.fold, &orange.base, &orange.ink)
}

fn newsflash() -> String {
    const BOLT_VERTS: &[(f64, f64)] = &[
        (36.6, 13.6),
        (20.6, 34.4),
        (31.0, 34.4),
        (27.4, 50.4),
        (43.4, 29.6),
        (33.0, 29.6),
    ];
    let orange = Tones::app("orange");
    let shadow = ground_shadow("nf", 32.0, 58.5, 20.5, 1.9, 0.22);
    let tile = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let body = satin_shape("nf", &tile, &orange.light, &orange.deep, &orange.ink);
    let bolt = rounded_poly(BOLT_VERTS, 1.3);
    let bolt_grad = vgrad("nfb", "#ffffff", &orange.pale);
    let ink = &orange.ink;
    format!(
        r#"{shadow}{body}{bolt_grad}<path d="{bolt}" fill="{ink}" opacity="0.26" transform="translate(0 1.4)"/><path d="{bolt}" fill="url(#nfb)"/>"#
    )
}

fn internet_chat() -> String {
    const BACK: &str = "M28.5 11.2H51.5C54.8 11.2 57.5 13.9 57.5 17.2V30.4C57.5 33.7 54.8 36.4 51.5 36.4H50.2L53.6 41.2C54.2 42.0 53.3 43.0 52.4 42.5L43.6 36.4H28.5C25.2 36.4 22.5 33.7 22.5 30.4V17.2C22.5 13.9 25.2 11.2 28.5 11.2Z";
    const FRONT: &str = "M12.5 20.5H37.5C40.8 20.5 43.5 23.2 43.5 26.5V40.8C43.5 44.1 40.8 46.8 37.5 46.8H21.2L11.6 52.6C10.7 53.1 9.8 52.1 10.4 51.3L13.8 46.8H12.5C9.2 46.8 6.5 44.1 6.5 40.8V26.5C6.5 23.2 9.2 20.5 12.5 20.5Z";
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let shadow = ground_shadow("ic", 32.0, 55.0, 22.0, 2.0, 0.22);
    let back_svg = satin_shape("icb", BACK, &blue.light, &blue.deep, &blue.ink);
    let front_svg = satin_shape("ict", FRONT, &teal.light, &teal.deep, &teal.ink);
    let dots = circ(17.5, 33.6, 2.7) + &circ(25.0, 33.6, 2.7) + &circ(32.5, 33.6, 2.7);
    let dot_grad = vgrad("icd", "#ffffff", &teal.pale);
    let (blue_ink, teal_ink) = (&blue.ink, &teal.ink);
    format!(
        r#"<defs><clipPath id="icc"><path d="{BACK}"/></clipPath></defs>{shadow}{back_svg}<g clip-path="url(#icc)"><path d="{FRONT}" fill="{blue_ink}" opacity="0.26" transform="translate(1.8 -1.4)"/></g>{front_svg}{dot_grad}<path d="{dots}" fill="{teal_ink}" opacity="0.24" transform="translate(0 1.0)"/><path d="{dots}" fill="url(#icd)"/>"#
    )
}
