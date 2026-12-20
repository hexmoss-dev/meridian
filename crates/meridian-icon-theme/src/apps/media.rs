//! Video, music, streaming, recording, audio production, and `PipeWire`
//! application icons as free sculpted silhouettes.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dark_metal, dgrad, satin_shape, silver_metal, vgrad, vgrad3};
use crate::{
    draw::{
        circ, f2, fill, fill_with, ground_shadow, inner_top_rim, line, num, optical_play_triangle,
        rr, subtle_contour_stroke,
    },
    marks::{arc_band, on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

pub const LINKS: &[AliasGroup] = &[
    ("vlc", &["org.videolan.VLC"]),
    ("mpv", &["io.mpv.Mpv", "mpv-icon-8bit-64x64"]),
    ("gnome-mpv", &["io.github.celluloid_player.Celluloid"]),
    (
        "multimedia-video-player",
        &[
            "video-player",
            "org.gnome.Showtime",
            "org.gnome.Totem",
            "dragonplayer",
            "io.elementary.videos",
            "deepin-media-player",
        ],
    ),
    ("kodi", &["tv.kodi.Kodi"]),
    ("stremio", &["com.stremio.Stremio", "smartcode-stremio"]),
    (
        "jellyfin",
        &[
            "com.github.iwalton3.jellyfin-media-player",
            "com.github.iwalton3.jellyfin-mpv-shim",
            "jellyfin-desktop",
            "org.jellyfin.JellyfinServer",
        ],
    ),
    (
        "plexhometheater",
        &[
            "tv.plex.PlexDesktop",
            "plex",
            "plex-desktop",
            "plex-media-player",
            "plexmediaserver",
            "plex-htpc",
            "tv.plex.PlexHTPC",
        ],
    ),
    ("freetube", &["io.freetubeapp.FreeTube", "freetube-bin"]),
    ("spotify-client", &["com.spotify.Client", "spotify"]),
    ("cider", &["sh.cider.Cider"]),
    ("tidal-hifi", &["com.mastermindzh.tidal-hifi", "tidal"]),
    (
        "youtube-music",
        &[
            "appimagekit-youtube-music",
            "youtube-music-desktop-app",
            "app.ytmdesktop.ytmdesktop",
            "appimagekit-youtube-music-desktop-app",
        ],
    ),
    (
        "multimedia-audio-player",
        &[
            "org.gnome.Music",
            "gnome-music",
            "elisa",
            "org.kde.elisa",
            "juk",
            "org.kde.juk",
            "audio-player",
            "io.elementary.music",
            "lxmusic",
            "deepin-music-player",
        ],
    ),
    ("strawberry", &["org.strawberrymusicplayer.strawberry"]),
    ("clementine", &["org.clementine_player.Clementine"]),
    ("audacity", &["org.audacityteam.Audacity"]),
    ("obs", &["com.obsproject.Studio"]),
    ("gpu-screen-recorder", &["com.dec05eba.gpu_screen_recorder"]),
    ("kdenlive", &["org.kde.kdenlive"]),
    ("resolve", &["DV_Resolve", "davinci-resolve"]),
    ("hb-icon", &["fr.handbrake.ghb"]),
    ("shotcut", &["org.shotcut.Shotcut"]),
    (
        "pulseeffects",
        &[
            "com.github.wwmm.easyeffects",
            "easyeffects",
            "com.github.wwmm.pulseeffects",
        ],
    ),
    (
        "kmix",
        &[
            "org.pulseaudio.pavucontrol",
            "pavucontrol",
            "com.saivert.pwvucontrol",
            "gnome-volume-control",
            "alsamixergui",
            "pasystray",
            "xfce4-mixer",
        ],
    ),
    (
        "ardour",
        &[
            "org.ardour.Ardour",
            "ardour6",
            "ardour7",
            "ardour8",
            "Ardour-Ardour_8.0.0",
        ],
    ),
    (
        "musescore",
        &[
            "org.musescore.MuseScore",
            "mscore",
            "Musescore",
            "appimagekit-mscore-portable",
        ],
    ),
    ("mixxx", &["org.mixxx.Mixxx", "mixxx-icon", "mixxx_icon"]),
    ("picard", &["org.musicbrainz.Picard"]),
];

pub fn icons() -> Vec<AppIcon> {
    vec![
        ("vlc", vlc()),
        ("mpv", mpv()),
        ("gnome-mpv", gnome_mpv()),
        ("multimedia-video-player", multimedia_video_player()),
        ("kodi", kodi()),
        ("stremio", stremio()),
        ("jellyfin", jellyfin()),
        ("plexhometheater", plexhometheater()),
        ("freetube", freetube()),
        ("spotify-client", spotify_client()),
        ("cider", cider()),
        ("tidal-hifi", tidal_hifi()),
        ("youtube-music", youtube_music()),
        ("multimedia-audio-player", multimedia_audio_player()),
        ("strawberry", strawberry()),
        ("clementine", clementine()),
        ("de.haeckerfelix.Shortwave", shortwave()),
        ("org.gnome.Podcasts", podcasts()),
        ("com.rafaelmardojai.Blanket", blanket()),
        ("audacity", audacity()),
        ("obs", obs()),
        ("gpu-screen-recorder", gpu_screen_recorder()),
        ("kdenlive", kdenlive()),
        ("resolve", resolve()),
        ("hb-icon", handbrake()),
        ("shotcut", shotcut()),
        ("pulseeffects", pulseeffects()),
        ("org.pipewire.Helvum", helvum()),
        ("kmix", kmix()),
        ("ardour", ardour()),
        ("cockos-reaper", reaper()),
        ("musescore", musescore()),
        ("mixxx", mixxx()),
        ("picard", picard()),
    ]
}

fn disc_base(id: &str, top: &str, bottom: &str, contour: &str) -> String {
    let disc = circ(32.0, 32.0, 25.4);
    ground_shadow(id, 32.0, 58.6, 17.5, 1.9, 0.22) + &satin_shape(id, &disc, top, bottom, contour)
}

fn diag_satin(id: &str, path_d: &str, top_left: &str, bottom_right: &str, contour: &str) -> String {
    dgrad(id, top_left, bottom_right)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, "#ffffff", 0.34, 1.5, None)
        + &subtle_contour_stroke(id, path_d, contour, 0.10, 0.28, 0.75, None)
}

fn diamond_path(cx: f64, cy: f64, half: f64, r: f64) -> String {
    rounded_poly(
        &[
            (cx, cy - half),
            (cx + half, cy),
            (cx, cy + half),
            (cx - half, cy),
        ],
        r,
    )
}

fn vinyl_grooves(cx: f64, cy: f64, radii: &[f64], color: &str, opacity: f64) -> String {
    let mut out = String::new();
    for &radius in radii {
        let _ = write!(
            out,
            r#"<circle cx="{}" cy="{}" r="{}" fill="none" stroke="{color}" stroke-opacity="{}" stroke-width="0.9"/>"#,
            f2(cx),
            f2(cy),
            f2(radius),
            num(opacity),
        );
    }
    out
}

fn beamed_notes(cx: f64, cy: f64, scale: f64, color: &str) -> String {
    let lx = cx - 6.2 * scale;
    let ly = cy + 6.8 * scale;
    let rx = cx + 5.6 * scale;
    let ry = cy + 4.8 * scale;
    let sw = 2.5 * scale;
    let left_stem_x = lx + 2.4 * scale;
    let right_stem_x = rx + 2.4 * scale;
    let left_top = cy - 6.6 * scale;
    let right_top = cy - 8.8 * scale;
    let beam = rounded_poly(
        &[
            (left_stem_x - sw * 0.5, left_top - 1.2 * scale),
            (right_stem_x + sw * 0.5, right_top - 1.2 * scale),
            (right_stem_x + sw * 0.5, right_top + 2.6 * scale),
            (left_stem_x - sw * 0.5, left_top + 2.6 * scale),
        ],
        1.1 * scale,
    );
    let left_stem = rr(
        left_stem_x - sw * 0.5,
        left_top,
        sw,
        ly - left_top,
        sw * 0.45,
    );
    let right_stem = rr(
        right_stem_x - sw * 0.5,
        right_top,
        sw,
        ry - right_top,
        sw * 0.45,
    );
    format!(
        r#"<g fill="{color}"><ellipse cx="{}" cy="{}" rx="{}" ry="{}" transform="rotate(-18 {} {})"/><ellipse cx="{}" cy="{}" rx="{}" ry="{}" transform="rotate(-18 {} {})"/><path d="{left_stem}"/><path d="{right_stem}"/><path d="{beam}"/></g>"#,
        f2(lx),
        f2(ly),
        f2(4.0 * scale),
        f2(3.1 * scale),
        f2(lx),
        f2(ly),
        f2(rx),
        f2(ry),
        f2(4.0 * scale),
        f2(3.1 * scale),
        f2(rx),
        f2(ry),
    )
}

fn play_mark(cx: f64, cy: f64, h: f64, r: f64, color: &str, shadow_color: &str) -> String {
    let tri = optical_play_triangle(cx, cy, h, r);
    fill_with(
        &tri,
        shadow_color,
        r#" opacity="0.34" transform="translate(0 1.0)""#,
    ) + &fill(&tri, color)
}

fn vlc() -> String {
    let orange = Tones::app("orange");
    let base = rounded_poly(
        &[
            (13.8, 46.2),
            (50.2, 46.2),
            (54.5, 53.5),
            (54.5, 56.5),
            (9.5, 56.5),
            (9.5, 53.5),
        ],
        2.6,
    );
    let cone = "M28.6 8.2Q32 6.8 35.4 8.2L47.8 49.4Q32 52.8 16.2 49.4Z";
    let band1 = "M19.5 22.0Q32 25.0 44.5 22.0L46.8 29.8Q32 32.8 17.2 29.8Z";
    let band2 = "M15.6 35.2Q32 38.6 48.4 35.2L50.8 43.2Q32 46.6 13.2 43.2Z";
    let base_lip = rr(9.8, 52.8, 44.4, 3.6, 1.8);
    let shadow = ground_shadow("vlc", 32.0, 58.0, 21.0, 2.0, 0.24);
    let base_shape = satin_shape("vlcb", &base, &orange.base, &orange.deep, &orange.ink);
    let cone_g = vgrad("vlcc", &orange.light, &orange.base);
    let rim = inner_top_rim("vlcc", cone, "#ffffff", 0.34, 1.5, None);
    let contour = subtle_contour_stroke("vlcc", cone, &orange.ink, 0.10, 0.30, 0.75, None);
    format!(
        r#"<defs><clipPath id="cpvlc"><path d="{cone}"/></clipPath></defs>{shadow}{base_shape}<path d="{base_lip}" fill="{ink}" opacity="0.24"/>{cone_g}<path d="{cone}" fill="url(#vlcc)"/><g clip-path="url(#cpvlc)"><path d="{band1}" fill="{pale}"/><path d="{band2}" fill="{pale}"/></g>{rim}{contour}"#,
        ink = orange.ink,
        pale = orange.pale,
    )
}

fn mpv() -> String {
    let violet = Tones::app("violet");
    let disc = circ(32.0, 32.0, 25.5);
    let offset_disc = circ(30.2, 30.2, 19.2);
    let center_disc = circ(32.0, 32.0, 13.0);
    let play = optical_play_triangle(32.0, 32.0, 13.6, 1.3);
    let shadow = ground_shadow("mpv", 32.0, 58.6, 17.5, 1.9, 0.22);
    let base_grad = vgrad3("mpvb", &violet.light, &violet.base, &violet.deep);
    let inner_grad = dgrad("mpvo", &violet.deep, &violet.ink);
    let play_grad = vgrad("mpvp", &violet.deep, &violet.ink);
    let rim = inner_top_rim("mpvr", &disc, "#ffffff", 0.38, 1.5, None);
    let contour = subtle_contour_stroke("mpvk", &disc, &violet.ink, 0.10, 0.28, 0.75, None);
    format!(
        r##"<defs><clipPath id="mpvc"><path d="{disc}"/></clipPath></defs>{base_grad}{inner_grad}{play_grad}{shadow}<g clip-path="url(#mpvc)"><path d="{disc}" fill="url(#mpvb)"/><path d="{offset_disc}" fill="url(#mpvo)" opacity="0.78"/></g>{rim}{contour}<path d="{center_disc}" fill="{ink}" opacity="0.28" transform="translate(0 1.2)"/><path d="{center_disc}" fill="#ffffff"/><path d="{play}" fill="url(#mpvp)"/>"##,
        ink = violet.ink,
    )
}

fn gnome_mpv() -> String {
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let outer = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("gmpv", 32.0, 58.6, 17.5, 1.9, 0.22);
    let disc = diag_satin("gmpv", &outer, &blue.light, &violet.deep, &violet.ink);
    let mut holes = String::new();
    for deg in [45.0, 135.0, 225.0, 315.0] {
        let (hx, hy) = on_circle(32.0, 32.0, 16.5, deg);
        let _ = write!(
            holes,
            r#"<circle cx="{}" cy="{}" r="4.6" fill="{}" opacity="0.78"/><circle cx="{}" cy="{}" r="4.6" fill="none" stroke="{}" stroke-opacity="0.30" stroke-width="0.8"/>"#,
            f2(hx),
            f2(hy),
            violet.ink,
            f2(hx),
            f2(hy),
            blue.pale,
        );
    }
    let hub_d = circ(32.0, 32.0, 9.8);
    let hub = vgrad("gmpvh", &blue.pale, &violet.fold)
        + &format!(r#"<path d="{hub_d}" fill="url(#gmpvh)"/>"#);
    let play = fill(&optical_play_triangle(32.2, 32.0, 10.2, 1.4), &violet.ink);
    format!("{shadow}{disc}{holes}{hub}{play}")
}

fn multimedia_video_player() -> String {
    let violet = Tones::app("violet");
    let body = rr(6.5, 22.0, 51.0, 31.0, 5.5);
    let rail = rr(6.5, 21.5, 51.0, 6.2, 2.0);
    let clapper = rounded_poly(&[(6.5, 16.0), (56.2, 11.0), (57.2, 17.2), (7.5, 22.2)], 2.2);
    let shadow = ground_shadow("mvp", 32.0, 55.0, 22.5, 2.0, 0.22);
    let body_s = satin_shape("mvpb", &body, &violet.light, &violet.deep, &violet.ink);
    let clap_g = dark_metal("mvpc");
    let mut top_stripes = String::new();
    let mut bot_stripes = String::new();
    for idx in 0..4 {
        let x0 = 15.0 + f64::from(idx) * 11.2;
        let _ = write!(
            top_stripes,
            r#"<path d="M{} 10L{} 10L{} 24L{} 24Z" fill="{}"/>"#,
            f2(x0),
            f2(x0 + 5.2),
            f2(x0 + 1.2),
            f2(x0 - 4.0),
            violet.pale,
        );
        let _ = write!(
            bot_stripes,
            r#"<path d="M{} 21L{} 21L{} 28.5L{} 28.5Z" fill="{}"/>"#,
            f2(x0 - 2.0),
            f2(x0 + 3.2),
            f2(x0 + 6.4),
            f2(x0 + 1.2),
            violet.pale,
        );
    }
    let play = play_mark(32.2, 40.0, 14.5, 1.9, &violet.pale, &violet.ink);
    let clap_rim = inner_top_rim("mvpr", &clapper, "#ffffff", 0.30, 1.3, None);
    let clap_cnt = subtle_contour_stroke("mvpk", &clapper, gr::INK, 0.14, 0.30, 0.75, None);
    format!(
        r#"<defs><clipPath id="cpmvpc"><path d="{clapper}"/></clipPath><clipPath id="cpmvpr"><path d="{rail}"/></clipPath></defs>{shadow}{body_s}{clap_g}<path d="{rail}" fill="{mid_dark}"/><g clip-path="url(#cpmvpr)">{bot_stripes}</g><path d="{clapper}" fill="url(#mvpc)"/><g clip-path="url(#cpmvpc)">{top_stripes}</g>{clap_rim}{clap_cnt}<circle cx="10.2" cy="21.2" r="2.2" fill="{hi}"/>{play}"#,
        mid_dark = gr::MID_DARK,
        hi = gr::HI,
    )
}

fn kodi() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let outer = diamond_path(32.0, 32.0, 25.4, 4.8);
    let left_wing = rounded_poly(&[(6.0, 32.0), (21.0, 17.0), (21.0, 47.0)], 1.2);
    let top_facet = rounded_poly(
        &[(25.6, 12.0), (32.0, 6.0), (42.5, 13.85), (25.6, 28.75)],
        1.4,
    );
    let right_chevron = rounded_poly(
        &[(28.85, 32.0), (45.8, 15.05), (58.0, 32.0), (45.8, 48.95)],
        1.6,
    );
    let bot_facet = rounded_poly(
        &[(25.6, 35.25), (42.5, 50.15), (32.0, 57.5), (25.6, 52.0)],
        1.4,
    );
    let shadow = ground_shadow("kodi", 32.0, 58.4, 16.5, 1.9, 0.22);
    let k_grad = vgrad("kodik", "#ffffff", &blue.pale);
    let left_g = vgrad("kodil", &blue.light, &teal.base);
    let top_g = vgrad("kodit", &teal.light, &blue.base);
    let right_g = dgrad("kodir", &blue.light, &teal.deep);
    let bot_g = vgrad("kodib", &blue.base, &blue.deep);
    let rim = inner_top_rim("kodi", &outer, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("kodi", &outer, &blue.ink, 0.12, 0.32, 0.8, None);
    format!(
        r##"<defs><clipPath id="cpkodi"><path d="{outer}"/></clipPath></defs>{shadow}{k_grad}{left_g}{top_g}{right_g}{bot_g}<g clip-path="url(#cpkodi)"><path d="{outer}" fill="url(#kodik)"/><g fill="{ink}" opacity="0.22" transform="translate(0 0.8)"><path d="{left_wing}"/><path d="{top_facet}"/><path d="{right_chevron}"/><path d="{bot_facet}"/></g><path d="{left_wing}" fill="url(#kodil)"/><path d="{top_facet}" fill="url(#kodit)"/><path d="{right_chevron}" fill="url(#kodir)"/><path d="{bot_facet}" fill="url(#kodib)"/><path d="M29.4 31.4L44.2 16.6M26.4 36.05L40.4 50.05" fill="none" stroke="#ffffff" stroke-opacity="0.26" stroke-width="1.1" stroke-linecap="round"/></g>{rim}{contour}"##,
        ink = blue.ink,
    )
}

fn stremio() -> String {
    let violet = Tones::app("violet");
    let blue = Tones::app("blue");
    let d = diamond_path(32.0, 32.0, 25.0, 5.0);
    let shadow = ground_shadow("strm", 32.0, 58.4, 16.5, 1.9, 0.22);
    let shape = diag_satin("strm", &d, &violet.light, &blue.deep, &violet.ink);
    let facet = "M32 6L58 32L6 32Z";
    let play = play_mark(32.4, 32.0, 19.0, 2.4, &violet.pale, &violet.ink);
    format!(
        r#"<defs><clipPath id="cpstrm"><path d="{d}"/></clipPath></defs>{shadow}{shape}<path d="{facet}" fill="{pale}" opacity="0.16" clip-path="url(#cpstrm)"/>{play}"#,
        pale = violet.pale,
    )
}

fn jellyfin() -> String {
    let violet = Tones::app("violet");
    let blue = Tones::app("blue");
    let outer = "M32 8.2C36.8 8.2 52.8 39.2 52.8 47.4C52.8 53.6 44.2 56.5 32 56.5C19.8 56.5 11.2 53.6 11.2 47.4C11.2 39.2 27.2 8.2 32 8.2Z";
    let mid = "M32 21.8C35.2 21.8 44.4 39.4 44.4 44.6C44.4 48.4 39.2 50.2 32 50.2C24.8 50.2 19.6 48.4 19.6 44.6C19.6 39.4 28.8 21.8 32 21.8Z";
    let core = "M32 32.4C33.8 32.4 38.6 41.2 38.6 44.0C38.6 46.1 35.8 47.0 32 47.0C28.2 47.0 25.4 46.1 25.4 44.0C25.4 41.2 30.2 32.4 32 32.4Z";
    let shadow = ground_shadow("jfin", 32.0, 58.2, 18.5, 1.9, 0.22);
    let body = diag_satin("jfin", outer, &violet.light, &blue.base, &blue.ink);
    let inner_g = dgrad("jfinc", &violet.base, &blue.deep);
    format!(
        r#"{shadow}{body}{inner_g}<path d="{mid}" fill="{pale}" opacity="0.92"/><path d="{core}" fill="url(#jfinc)"/>"#,
        pale = violet.pale,
    )
}

fn plexhometheater() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let back = rounded_poly(
        &[
            (9.0, 8.5),
            (34.5, 8.5),
            (55.0, 32.0),
            (34.5, 55.5),
            (9.0, 55.5),
            (23.5, 32.0),
        ],
        3.6,
    );
    let arrow = rounded_poly(
        &[
            (18.5, 13.5),
            (32.5, 13.5),
            (49.0, 32.0),
            (32.5, 50.5),
            (18.5, 50.5),
            (33.5, 32.0),
        ],
        2.6,
    );
    let shadow = ground_shadow("plex", 32.0, 57.4, 19.5, 2.0, 0.24);
    let back_s = satin_shape("plexb", &back, gr::DEEP, gr::INK, gr::INK);
    let arrow_s = satin_shape("plexa", &arrow, &amber.light, &orange.base, &orange.ink);
    format!(
        r#"{shadow}<g transform="translate(32 32) scale(1.06) translate(-32 -32)">{back_s}{arrow_s}</g>"#
    )
}

fn freetube() -> String {
    let pink = Tones::app("pink");
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let badge = rr(6.0, 6.0, 52.0, 52.0, 12.0);
    let f_frame = rounded_poly(
        &[
            (16.5, 14.5),
            (47.5, 14.5),
            (47.5, 23.0),
            (25.5, 23.0),
            (25.5, 49.5),
            (16.5, 49.5),
        ],
        2.6,
    );
    let play = optical_play_triangle(36.6, 35.2, 18.0, 2.2);
    let shadow = ground_shadow("ftub", 32.0, 58.5, 20.5, 1.9, 0.20);
    let badge_g = vgrad3("ftubb", "#ffffff", gr::HI, gr::PAGE);
    let badge_rim = inner_top_rim("ftubb", &badge, "#ffffff", 0.55, 1.6, None);
    let badge_cnt = subtle_contour_stroke("ftubb", &badge, gr::DEEP, 0.14, 0.30, 0.8, None);
    let f_shape = satin_shape("ftubf", &f_frame, &pink.light, &pink.deep, &pink.ink);
    let play_shape = diag_satin("ftubp", &play, &teal.light, &blue.deep, &blue.ink);
    format!(
        r#"{shadow}{badge_g}<path d="{badge}" fill="url(#ftubb)"/>{badge_rim}{badge_cnt}<g fill="{ink}" opacity="0.16" transform="translate(0 1.2)"><path d="{f_frame}"/><path d="{play}"/></g>{f_shape}{play_shape}"#,
        ink = gr::INK,
    )
}

fn spotify_client() -> String {
    let green = Tones::app("green");
    let base = disc_base("spot", &green.light, &green.base, &green.ink);
    let w1 = "M17.8 24.4Q32.5 19.6 47.4 26.2";
    let w2 = "M20.2 32.4Q32.4 28.6 44.6 34.0";
    let w3 = "M22.8 40.2Q32.2 37.4 41.6 41.6";
    let mut waves = String::new();
    for (d, width) in [(w1, 4.2), (w2, 3.6), (w3, 3.0)] {
        let _ = write!(
            waves,
            r#"<path d="{d}" fill="none" stroke="{}" stroke-opacity="0.28" stroke-width="{}" stroke-linecap="round" transform="translate(0 1.0)"/>{}"#,
            green.pale,
            num(width),
            line(d, &green.ink, width, "round"),
        );
    }
    format!("{base}{waves}")
}

fn cider() -> String {
    let pink = Tones::app("pink");
    let base = disc_base("cid", &pink.light, &pink.deep, &pink.ink);
    let grooves = vinyl_grooves(32.0, 32.0, &[21.8, 18.8], &pink.ink, 0.22);
    let ring = circ(32.0, 32.0, 15.4);
    let center = circ(32.0, 32.0, 12.2);
    let ring_g = silver_metal("cidr");
    let notes = beamed_notes(32.0, 32.0, 0.72, &pink.pale);
    format!(
        r#"{base}{grooves}{ring_g}<path d="{ring}" fill="url(#cidr)"/><path d="{center}" fill="{deep}"/>{notes}"#,
        deep = pink.deep,
    )
}

fn tidal_hifi() -> String {
    let slate = Tones::app("slate");
    let centers = [(13.8, 22.9), (32.0, 22.9), (50.2, 22.9), (32.0, 41.1)];
    let half = 9.0;
    let shadow = ground_shadow("tdl", 32.0, 52.2, 16.5, 1.9, 0.22);
    let light_grad = vgrad3("tdls", gr::HI, gr::PAGE, gr::LIGHT);
    let dark_grad = vgrad("tdld", &slate.base, &slate.deep);
    let mut out = format!("{shadow}{light_grad}{dark_grad}");
    for (idx, (cx, cy)) in centers.into_iter().enumerate() {
        let outer = diamond_path(cx, cy, half, 1.6);
        let right_facet = format!(
            "M{} {}L{} {}L{} {}Z",
            f2(cx),
            f2(cy - half - 0.5),
            f2(cx + half + 0.5),
            f2(cy),
            f2(cx),
            f2(cy + half + 0.5),
        );
        let top_glint = format!(
            "M{} {}L{} {}L{} {}Z",
            f2(cx),
            f2(cy - half - 0.5),
            f2(cx),
            f2(cy),
            f2(cx - half - 0.5),
            f2(cy),
        );
        let lower_bevel = format!(
            "M{} {}L{} {}L{} {}Z",
            f2(cx),
            f2(cy),
            f2(cx + half + 0.5),
            f2(cy),
            f2(cx),
            f2(cy + half + 0.5),
        );
        let id = format!("tdl{idx}");
        let rim = inner_top_rim(&id, &outer, "#ffffff", 0.44, 1.5, None);
        let contour = subtle_contour_stroke(&id, &outer, &slate.ink, 0.14, 0.34, 0.8, None);
        let _ = write!(
            out,
            r##"<defs><clipPath id="cp{id}"><path d="{outer}"/></clipPath></defs><g clip-path="url(#cp{id})"><path d="{outer}" fill="url(#tdls)"/><path d="{right_facet}" fill="url(#tdld)"/><path d="{top_glint}" fill="#ffffff" opacity="0.34"/><path d="{lower_bevel}" fill="{ink}" opacity="0.24"/><path d="M{} {}V{}" stroke="#ffffff" stroke-opacity="0.32" stroke-width="0.9"/></g>{rim}{contour}"##,
            f2(cx),
            f2(cy - half + 1.4),
            f2(cy + half - 1.4),
            ink = slate.ink,
        );
    }
    out
}

fn youtube_music() -> String {
    let pink = Tones::app("pink");
    let base = disc_base("ytm", &pink.light, &pink.deep, &pink.ink);
    let play = play_mark(32.2, 32.0, 14.0, 1.6, &pink.pale, &pink.ink);
    format!(
        r#"{base}<circle cx="32" cy="32" r="15.4" fill="none" stroke="{pale}" stroke-width="2.5"/>{play}"#,
        pale = pink.pale,
    )
}

fn multimedia_audio_player() -> String {
    let pink = Tones::app("pink");
    let violet = Tones::app("violet");
    let disc = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("map", 32.0, 58.6, 17.5, 1.9, 0.22);
    let base = diag_satin("map", &disc, &pink.light, &violet.deep, &violet.ink);
    let grooves = vinyl_grooves(32.0, 32.0, &[21.4, 17.6], &violet.ink, 0.20);
    let sheen = arc_band(32.0, 32.0, 19.5, 4.2, 200.0, 258.0);
    let notes_shadow = beamed_notes(32.0, 33.0, 0.96, &violet.ink);
    let notes = beamed_notes(32.0, 32.0, 0.96, &pink.pale);
    format!(
        r##"{shadow}{base}{grooves}<path d="{sheen}" fill="#ffffff" opacity="0.14"/><g opacity="0.30">{notes_shadow}</g>{notes}"##
    )
}

fn strawberry() -> String {
    let pink = Tones::app("pink");
    let green = Tones::app("green");
    let amber = Tones::app("amber");
    let berry = "M32 17.5C43.5 17.5 50.5 23.0 50.5 32.0C50.5 42.5 40.5 56.5 32 56.5C23.5 56.5 13.5 42.5 13.5 32.0C13.5 23.0 20.5 17.5 32 17.5Z";
    let stem = rr(30.2, 7.5, 3.6, 10.5, 1.8);
    let leaves = "M32 14.0C38.5 11.5 46.5 13.5 48.0 18.8C43.0 21.8 37.5 21.2 32 19.6C26.5 21.2 21.0 21.8 16.0 18.8C17.5 13.5 25.5 11.5 32 14.0Z";
    let mid_leaf = "M32 14.5C36.0 18.2 37.2 22.8 32 25.5C26.8 22.8 28.0 18.2 32 14.5Z";
    let shadow = ground_shadow("strw", 32.0, 58.2, 14.0, 1.9, 0.22);
    let body = satin_shape("strwb", berry, &pink.light, &pink.deep, &pink.ink);
    let calyx = satin_shape("strwc", leaves, &green.light, &green.deep, &green.ink);
    let mut seeds = String::new();
    for (sx, sy) in [
        (22.5, 29.0),
        (32.0, 30.5),
        (41.5, 29.0),
        (26.5, 38.5),
        (37.5, 38.5),
        (32.0, 47.0),
    ] {
        let _ = write!(
            seeds,
            r#"<ellipse cx="{}" cy="{}" rx="1.4" ry="2.1" fill="{}" opacity="0.88"/>"#,
            f2(sx),
            f2(sy),
            amber.pale,
        );
    }
    format!(
        r#"{shadow}{body}{seeds}<path d="{stem}" fill="{deep}"/>{calyx}<path d="{mid_leaf}" fill="{base}"/>"#,
        deep = green.deep,
        base = green.base,
    )
}

fn clementine() -> String {
    const OUTER: &str = concat!(
        "M18.0 8.2",
        "C6.5 19.8 6.5 38.2 17.5 49.0",
        "C28.5 59.5 46.8 57.5 56.5 45.6",
        "C57.8 44.0 56.8 41.8 54.6 41.4",
        "C37.5 38.5 26.2 26.8 22.4 10.0",
        "C21.9 7.6 19.6 6.6 18.0 8.2Z",
    );
    const PITH: &str = concat!(
        "M19.0 10.8",
        "C10.6 21.0 10.6 36.8 19.8 46.0",
        "C29.2 55.0 44.6 53.6 53.6 43.8",
        "C54.3 43.0 53.8 42.1 52.6 41.9",
        "C36.8 39.2 25.6 27.6 21.6 11.4",
        "C21.2 10.2 19.9 9.7 19.0 10.8Z",
    );
    const PULP: &str = concat!(
        "M20.1 13.8",
        "C13.8 22.8 13.8 35.8 21.6 43.8",
        "C29.8 51.4 43.0 50.6 51.0 43.0",
        "C36.0 40.4 25.0 28.8 20.8 13.4",
        "C20.5 13.0 20.3 13.3 20.1 13.8Z",
    );
    const SHEEN: &str = "M18.4 22.4C16.2 29.8 18.0 37.8 24.4 43.2C30.4 48.2 38.6 48.8 45.6 45.6";
    const VEINS: &str = concat!(
        "M23.0 22.6L16.4 25.0",
        "M25.6 29.4L17.6 34.4",
        "M30.2 35.6L23.4 44.0",
        "M36.8 39.6L32.8 49.0",
        "M43.4 41.8L42.2 48.4",
    );
    const SHEEN_G: &str = r##"<defs><radialGradient id="clemg" cx="38%" cy="62%" r="60%"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.34"/><stop offset="100%" stop-color="#ffffff" stop-opacity="0"/></radialGradient></defs>"##;
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let shadow = ground_shadow("clem", 32.0, 57.6, 19.5, 1.9, 0.22);
    let rind = diag_satin("clemo", OUTER, &amber.light, &orange.deep, &orange.ink);
    let pith_g = vgrad("clemp", "#ffffff", &amber.pale);
    let pulp_g = dgrad("clemj", &amber.light, &orange.base);
    format!(
        r##"<defs><clipPath id="cpclem"><path d="{PULP}"/></clipPath></defs>{shadow}{rind}{pith_g}{pulp_g}{SHEEN_G}<path d="{PITH}" fill="url(#clemp)"/><path d="{PULP}" fill="url(#clemj)"/><g clip-path="url(#cpclem)"><path d="{PULP}" fill="url(#clemg)"/><path d="{VEINS}" fill="none" stroke="{pale}" stroke-opacity="0.44" stroke-width="1.2" stroke-linecap="round"/><path d="{SHEEN}" fill="none" stroke="#ffffff" stroke-opacity="0.34" stroke-width="2.0" stroke-linecap="round"/></g>"##,
        pale = amber.pale,
    )
}

fn shortwave() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let chassis = rr(6.0, 16.5, 52.0, 36.5, 6.0);
    let antenna = "M13.0 16.5L47.0 10.8";
    let grille = rr(10.5, 21.5, 22.5, 26.5, 3.0);
    let dial = rr(36.8, 21.5, 16.8, 9.8, 2.5);
    let knob = circ(45.2, 40.5, 7.2);
    let shadow = ground_shadow("shw", 32.0, 55.0, 23.0, 2.0, 0.22);
    let body = silver_metal("shwb")
        + &format!(r#"<path d="{chassis}" fill="url(#shwb)"/>"#)
        + &inner_top_rim("shwb", &chassis, "#ffffff", 0.45, 1.5, None)
        + &subtle_contour_stroke("shwb", &chassis, gr::MID_DARK, 0.12, 0.30, 0.75, None);
    let dial_g = vgrad("shwd", &amber.light, &amber.base);
    let knob_g = dark_metal("shwk");
    let mut holes = String::new();
    for row in 0..5 {
        for col in 0..4 {
            let hx = 14.5 + f64::from(col) * 4.8;
            let hy = 25.0 + f64::from(row) * 4.9;
            let _ = write!(
                holes,
                r#"<circle cx="{}" cy="{}" r="1.25" fill="{}"/>"#,
                f2(hx),
                f2(hy),
                gr::INK,
            );
        }
    }
    format!(
        r#"{shadow}{}{body}{dial_g}{knob_g}<circle cx="47.0" cy="10.8" r="1.6" fill="{base}"/><path d="{grille}" fill="{mid_dark}"/>{holes}<path d="{dial}" fill="url(#shwd)"/><path d="M46.2 22.8V30.0" stroke="{needle}" stroke-width="1.8" stroke-linecap="round"/><path d="{knob}" fill="url(#shwk)"/><circle cx="45.2" cy="40.5" r="4.4" fill="{light}" opacity="0.24"/><circle cx="47.8" cy="37.8" r="1.3" fill="{amber_pale}"/>"#,
        line(antenna, gr::BASE, 2.0, "round"),
        base = gr::BASE,
        mid_dark = gr::MID_DARK,
        needle = orange.base,
        light = gr::LIGHT,
        amber_pale = amber.pale,
    )
}

fn podcasts() -> String {
    let pink = Tones::app("pink");
    let shell = rr(5.0, 11.0, 54.0, 42.0, 7.5);
    let label = rr(10.0, 16.0, 44.0, 21.0, 3.0);
    let window = rr(14.5, 22.0, 35.0, 11.5, 5.75);
    let center_well = rr(28.0, 24.4, 8.0, 6.7, 1.4);
    let tape_strip = rr(28.6, 26.2, 6.8, 3.1, 0.8);
    let bridge = rounded_poly(
        &[(18.5, 43.0), (45.5, 43.0), (49.0, 53.0), (15.0, 53.0)],
        2.0,
    );
    let shadow = ground_shadow("pod", 32.0, 54.6, 23.0, 2.0, 0.22);
    let shell_g = vgrad3("podc", &pink.light, &pink.base, &pink.deep);
    let shell_rim = inner_top_rim("podc", &shell, "#ffffff", 0.36, 1.5, None);
    let shell_cnt = subtle_contour_stroke("podc", &shell, &pink.ink, 0.10, 0.30, 0.75, None);
    let label_g = vgrad("podl", "#ffffff", gr::HI);
    let label_cnt = subtle_contour_stroke("podl", &label, &pink.ink, 0.12, 0.24, 0.7, None);
    let win_g = vgrad("podw", gr::MID_DARK, gr::INK);
    let bridge_g = silver_metal("podb");
    let bridge_rim = inner_top_rim("podb", &bridge, "#ffffff", 0.45, 1.2, None);
    let bridge_cnt = subtle_contour_stroke("podb", &bridge, gr::MID_DARK, 0.12, 0.30, 0.75, None);
    let mut reels = String::new();
    for reel_x in [22.0_f64, 42.0] {
        let _ = write!(
            reels,
            r##"<circle cx="{cx}" cy="27.75" r="3.9" fill="#ffffff"/><circle cx="{cx}" cy="27.75" r="2.0" fill="{ink}"/>"##,
            cx = f2(reel_x),
            ink = gr::INK,
        );
        for deg in [30.0_f64, 150.0, 270.0] {
            let (sx, sy) = on_circle(reel_x, 27.75, 1.25, deg);
            let (ex, ey) = on_circle(reel_x, 27.75, 2.6, deg);
            let _ = write!(
                reels,
                r##"<path d="M{} {}L{} {}" stroke="#ffffff" stroke-width="1.1" stroke-linecap="round"/>"##,
                f2(sx),
                f2(sy),
                f2(ex),
                f2(ey),
            );
        }
    }
    let mut rivets = String::new();
    for (rx, ry) in [(9.2, 14.2), (54.8, 14.2), (9.2, 49.0), (54.8, 49.0)] {
        let _ = write!(
            rivets,
            r#"<circle cx="{}" cy="{}" r="0.95" fill="{}" opacity="0.34"/>"#,
            f2(rx),
            f2(ry),
            pink.ink,
        );
    }
    format!(
        r#"{shadow}{shell_g}{label_g}{win_g}{bridge_g}<path d="{shell}" fill="url(#podc)"/>{shell_rim}{shell_cnt}{rivets}<path d="{label}" fill="url(#podl)"/>{label_cnt}<path d="{window}" fill="url(#podw)"/><path d="{center_well}" fill="{deep}"/><path d="{tape_strip}" fill="{ink}"/>{reels}<path d="{bridge}" fill="{pink_ink}" opacity="0.22" transform="translate(0 -0.6)"/><path d="{bridge}" fill="url(#podb)"/>{bridge_rim}{bridge_cnt}<circle cx="23.5" cy="48.2" r="2.0" fill="{ink}"/><circle cx="40.5" cy="48.2" r="2.0" fill="{ink}"/><circle cx="29.0" cy="49.6" r="1.1" fill="{mid_dark}"/><circle cx="35.0" cy="49.6" r="1.1" fill="{mid_dark}"/>"#,
        deep = gr::DEEP,
        ink = gr::INK,
        mid_dark = gr::MID_DARK,
        pink_ink = pink.ink,
    )
}

fn blanket() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let outer = "M12.0 12.0Q32 10.8 52.0 12.0Q58.0 12.4 58.0 18.5L58.0 46.0Q58.0 52.0 52.0 52.0L12.0 52.0Q6.0 52.0 6.0 46.0L6.0 18.5Q6.0 12.4 12.0 12.0Z";
    let wave1 =
        "M6.0 25.5C16.0 19.5 24.5 29.5 34.5 25.5C44.0 21.8 50.5 26.5 58.0 23.0L58.0 52.0L6.0 52.0Z";
    let wave2 =
        "M6.0 37.5C15.5 32.5 24.0 41.0 34.0 37.0C43.5 33.2 51.0 39.0 58.0 35.5L58.0 52.0L6.0 52.0Z";
    let shadow = ground_shadow("blnk", 32.0, 54.4, 22.5, 2.0, 0.22);
    let top_g = vgrad("blnkt", &blue.light, &blue.base);
    let mid_g = vgrad("blnkm", &teal.light, &teal.base);
    let bot_g = vgrad("blnkb", &teal.base, &blue.deep);
    let rim = inner_top_rim("blnk", outer, "#ffffff", 0.34, 1.5, None);
    let contour = subtle_contour_stroke("blnk", outer, &blue.ink, 0.10, 0.28, 0.75, None);
    let drop1 = "M19.5 14.8C21.2 17.5 22.0 18.8 22.0 20.0A2.5 2.5 0 1 1 17.0 20.0C17.0 18.8 17.8 17.5 19.5 14.8Z";
    let drop2 = "M44.5 14.2C45.8 16.4 46.5 17.4 46.5 18.4A2.0 2.0 0 1 1 42.5 18.4C42.5 17.4 43.2 16.4 44.5 14.2Z";
    let mut stitch = String::new();
    for idx in 0..7 {
        let sx = 12.0 + f64::from(idx) * 6.6;
        let _ = write!(
            stitch,
            r#"<path d="M{} 46.5V50.2" stroke="{}" stroke-opacity="0.40" stroke-width="1.4" stroke-linecap="round"/>"#,
            f2(sx),
            teal.pale,
        );
    }
    format!(
        r#"<defs><clipPath id="cpblnk"><path d="{outer}"/></clipPath></defs>{shadow}{top_g}{mid_g}{bot_g}<g clip-path="url(#cpblnk)"><path d="{outer}" fill="url(#blnkt)"/><path d="{drop1}" fill="{pale}" opacity="0.65"/><path d="{drop2}" fill="{pale}" opacity="0.55"/><path d="{wave1}" fill="url(#blnkm)"/><path d="{wave2}" fill="url(#blnkb)"/>{stitch}</g>{rim}{contour}"#,
        pale = blue.pale,
    )
}

fn audacity() -> String {
    let blue = Tones::app("blue");
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let band = arc_band(32.0, 32.0, 20.6, 6.6, 172.0, 368.0);
    let cushion = arc_band(32.0, 32.0, 17.5, 2.2, 224.0, 316.0);
    let left_cup = rr(6.8, 31.0, 11.0, 23.8, 5.5);
    let right_cup = rr(46.2, 31.0, 11.0, 23.8, 5.5);
    let left_pad = rr(15.4, 33.4, 4.0, 19.0, 2.0);
    let right_pad = rr(44.6, 33.4, 4.0, 19.0, 2.0);
    let shadow = ground_shadow("auda", 32.0, 57.6, 19.5, 1.9, 0.22);
    let band_s = satin_shape("audab", &band, &blue.light, &blue.deep, &blue.ink);
    let lcup_s = satin_shape("audal", &left_cup, &blue.light, &blue.deep, &blue.ink);
    let rcup_s = satin_shape("audar", &right_cup, &blue.light, &blue.deep, &blue.ink);
    let wave_g = vgrad3("audaw", &amber.light, &orange.base, &orange.deep);
    let heights = [8.4_f64, 15.6, 22.0, 27.6, 22.0, 15.6, 8.4];
    let mut wave_bars = String::new();
    let mut wave_core = String::new();
    for (idx, height) in (0_u8..).zip(heights) {
        let cx = 21.2 + f64::from(idx) * 3.6;
        let bar = rr(cx - 1.2, 41.8 - height / 2.0, 2.4, height, 1.2);
        let core_h = (height * 0.48).max(3.0);
        let core = rr(cx - 0.65, 41.8 - core_h / 2.0, 1.3, core_h, 0.65);
        let _ = write!(wave_bars, r#"<path d="{bar}" fill="url(#audaw)"/>"#);
        let _ = write!(
            wave_core,
            r#"<path d="{core}" fill="{}" opacity="0.62"/>"#,
            amber.pale,
        );
    }
    format!(
        r#"{shadow}{wave_g}{wave_bars}{wave_core}<path d="{cushion}" fill="{blue_ink}" opacity="0.45"/>{band_s}<path d="{left_pad}" fill="{ink}"/><path d="{right_pad}" fill="{ink}"/>{lcup_s}{rcup_s}"#,
        blue_ink = blue.ink,
        ink = gr::INK,
    )
}

fn obs() -> String {
    const BLADE: [(f64, f64); 9] = [
        (-3.1, -17.6),
        (-7.1, -16.9),
        (-11.1, -14.7),
        (-14.1, -11.0),
        (-12.8, -4.8),
        (-4.4, -0.6),
        (2.8, -3.6),
        (-3.2, -3.2),
        (-8.8, -10.0),
    ];
    let disc = circ(32.0, 32.0, 25.5);
    let shadow = ground_shadow("obs", 32.0, 58.6, 17.5, 1.9, 0.22);
    let base = satin_shape("obsd", &disc, gr::MID_DARK, gr::INK, gr::INK);
    let white_g = vgrad("obsw", "#ffffff", gr::HI);
    let mut blade_paths = String::new();
    for angle in [0.0_f64, 120.0, 240.0] {
        let (sin_a, cos_a) = angle.to_radians().sin_cos();
        let pt = |(dx, dy): (f64, f64)| {
            format!(
                "{} {}",
                f2(32.0 + dx * cos_a - dy * sin_a),
                f2(32.0 + dx * sin_a + dy * cos_a),
            )
        };
        let _ = write!(
            blade_paths,
            "M{}C{} {} {}C{} {} {}C{} {} {}Z",
            pt(BLADE[0]),
            pt(BLADE[1]),
            pt(BLADE[2]),
            pt(BLADE[3]),
            pt(BLADE[4]),
            pt(BLADE[5]),
            pt(BLADE[6]),
            pt(BLADE[7]),
            pt(BLADE[8]),
            pt(BLADE[0]),
        );
    }
    format!(
        r#"{shadow}{base}{white_g}<g opacity="0.34" transform="translate(0 1.0)"><circle cx="32" cy="32" r="18.3" fill="none" stroke="{ink}" stroke-width="2.1"/><path d="{blade_paths}" fill="{ink}"/></g><circle cx="32" cy="32" r="18.3" fill="none" stroke="url(#obsw)" stroke-width="2.1"/><path d="{blade_paths}" fill="url(#obsw)"/>"#,
        ink = gr::INK,
    )
}

fn gpu_screen_recorder() -> String {
    let pink = Tones::app("pink");
    let body = rr(6.0, 11.0, 52.0, 36.5, 5.5);
    let screen = rr(9.5, 14.5, 45.0, 29.5, 3.0);
    let stand = rounded_poly(
        &[(26.5, 47.0), (37.5, 47.0), (41.0, 53.0), (23.0, 53.0)],
        1.6,
    );
    let dot = circ(32.0, 29.2, 6.4);
    let shadow = ground_shadow("gsr", 32.0, 54.8, 20.5, 2.0, 0.24);
    let stand_s = silver_metal("gsrs") + &format!(r#"<path d="{stand}" fill="url(#gsrs)"/>"#);
    let body_s = satin_shape("gsrb", &body, gr::DEEP, gr::MID_DARK, gr::INK);
    let dot_s = satin_shape("gsrd", &dot, &pink.light, &pink.deep, &pink.ink);
    let brackets = [
        "M14.5 23.0V18.5H19.5",
        "M49.5 23.0V18.5H44.5",
        "M14.5 35.5V40.0H19.5",
        "M49.5 35.5V40.0H44.5",
    ];
    let mut frame = String::new();
    for path in brackets {
        frame.push_str(&line(path, gr::PAGE, 2.2, "round"));
    }
    format!(
        r#"{shadow}{stand_s}{body_s}<path d="{screen}" fill="{ink}"/>{frame}<circle cx="32" cy="29.2" r="10.4" fill="{light}" opacity="0.22"/>{dot_s}"#,
        ink = gr::INK,
        light = pink.light,
    )
}

fn kdenlive() -> String {
    let blue = Tones::app("blue");
    let pink = Tones::app("pink");
    let badge = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let shadow = ground_shadow("kden", 32.0, 58.8, 19.5, 1.9, 0.22);
    let badge_s = satin_shape("kdenb", &badge, gr::DEEP, gr::INK, gr::INK);
    let clip_g = vgrad("kdenl", &blue.light, &blue.base);
    let mut clip_bars = String::new();
    for (row_y, width) in [
        (18.2_f64, 6.8_f64),
        (24.4, 12.2),
        (30.6, 16.8),
        (36.8, 13.6),
        (43.0, 8.6),
    ] {
        let bar = rr(28.4 - width, row_y, width, 3.6, 1.8);
        let _ = write!(
            clip_bars,
            r#"<path d="{bar}" fill="{ink}" opacity="0.34" transform="translate(0 0.9)"/><path d="{bar}" fill="url(#kdenl)"/>"#,
            ink = gr::INK,
        );
    }
    let needle = rr(30.8, 12.0, 2.6, 42.0, 1.3);
    let needle_g = vgrad("kdenp", &pink.light, &pink.deep);
    let cap = rounded_poly(&[(25.6, 9.8), (38.6, 9.8), (32.1, 17.6)], 1.4);
    let cap_s = satin_shape("kdenc", &cap, &pink.light, &pink.deep, &pink.ink);
    let play = rounded_poly(&[(37.4, 21.0), (52.2, 32.0), (37.4, 43.0)], 2.2);
    let play_s = satin_shape("kdenr", &play, &blue.light, &blue.deep, &blue.ink);
    format!(
        r#"{shadow}{badge_s}{clip_g}{needle_g}{clip_bars}<path d="{play}" fill="{ink}" opacity="0.34" transform="translate(0 1.2)"/>{play_s}<path d="{needle}" fill="{ink}" opacity="0.38" transform="translate(0.9 0.8)"/><path d="{cap}" fill="{ink}" opacity="0.38" transform="translate(0 1.1)"/><path d="{needle}" fill="url(#kdenp)"/>{cap_s}"#,
        ink = gr::INK,
    )
}

fn resolve() -> String {
    let blue = Tones::app("blue");
    let amber = Tones::app("amber");
    let pink = Tones::app("pink");
    let orange = Tones::app("orange");
    let badge = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let shadow = ground_shadow("rslv", 32.0, 58.8, 19.5, 1.9, 0.22);
    let badge_s = satin_shape("rslvb", &badge, &blue.ink, gr::INK, gr::INK);
    let lobes = [
        (
            "rslvt",
            32.0_f64,
            23.0_f64,
            blue.pale.as_str(),
            blue.light.as_str(),
            blue.base.as_str(),
            blue.ink.as_str(),
        ),
        (
            "rslvl",
            23.0,
            38.5,
            amber.pale.as_str(),
            amber.light.as_str(),
            amber.base.as_str(),
            amber.ink.as_str(),
        ),
        (
            "rslvr",
            41.0,
            38.5,
            pink.pale.as_str(),
            pink.light.as_str(),
            orange.base.as_str(),
            pink.ink.as_str(),
        ),
    ];
    let mut out = format!("{shadow}{badge_s}");
    for (id, cx, cy, inner, mid, outer, ink) in lobes {
        let disc = circ(cx, cy, 8.4);
        let rim = inner_top_rim(id, &disc, "#ffffff", 0.42, 1.3, None);
        let contour = subtle_contour_stroke(id, &disc, ink, 0.10, 0.28, 0.75, None);
        let _ = write!(
            out,
            r#"<defs><radialGradient id="{id}" cx="36%" cy="30%" r="68%"><stop offset="0%" stop-color="{inner}"/><stop offset="56%" stop-color="{mid}"/><stop offset="100%" stop-color="{outer}"/></radialGradient></defs><path d="{disc}" fill="{dark}" opacity="0.38" transform="translate(0 1.2)"/><path d="{disc}" fill="url(#{id})"/>{rim}{contour}"#,
            dark = gr::INK,
        );
    }
    out
}

fn handbrake() -> String {
    const CROWN: &str = concat!(
        "M26.2 24.0",
        "C20.2 21.8 14.0 19.2 11.4 15.0",
        "C15.8 14.2 19.4 15.8 21.8 18.4",
        "C19.0 14.0 17.6 10.6 18.6 8.6",
        "C21.4 10.0 23.4 12.6 24.4 15.6",
        "C24.6 11.4 25.2 7.8 26.2 6.8",
        "C27.2 7.8 27.8 11.4 28.0 15.6",
        "C29.0 12.6 31.0 10.0 33.8 8.6",
        "C34.8 10.6 33.4 14.0 30.6 18.4",
        "C33.0 15.8 36.6 14.2 41.0 15.0",
        "C38.4 19.2 32.2 21.8 26.2 24.0Z",
    );
    const FRUIT: &str = concat!(
        "M26.2 20.6",
        "C36.2 20.6 42.0 27.6 42.0 38.6",
        "C42.0 49.8 35.8 56.4 26.2 56.4",
        "C16.6 56.4 10.4 49.8 10.4 38.6",
        "C10.4 27.6 16.2 20.6 26.2 20.6Z",
    );
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let green = Tones::app("green");
    let teal = Tones::app("teal");
    let pink = Tones::app("pink");
    let shadow = ground_shadow("hb", 32.4, 58.0, 19.5, 1.9, 0.22);
    let crown_s = satin_shape("hbc", CROWN, &green.light, &green.deep, &green.ink);
    let fruit_g = vgrad3("hbp", &amber.light, &amber.base, &orange.deep);
    let fruit_rim = inner_top_rim("hbp", FRUIT, "#ffffff", 0.36, 1.5, None);
    let fruit_cnt = subtle_contour_stroke("hbp", FRUIT, &orange.ink, 0.12, 0.30, 0.75, None);
    let mut hatch = String::new();
    for offset in [-12.0_f64, -6.0, 0.0, 6.0, 12.0] {
        let y0 = (29.0 + offset).clamp(21.5, 54.0);
        let y1 = (46.0 + offset).clamp(21.5, 55.0);
        let _ = write!(
            hatch,
            r#"<path d="M11.0 {}L41.4 {}" stroke="{}" stroke-opacity="0.32" stroke-width="1.25"/><path d="M41.4 {}L11.0 {}" stroke="{}" stroke-opacity="0.32" stroke-width="1.25"/><path d="M11.0 {}L41.4 {}" stroke="{}" stroke-opacity="0.38" stroke-width="0.9"/><path d="M41.4 {}L11.0 {}" stroke="{}" stroke-opacity="0.38" stroke-width="0.9"/>"#,
            f2(y0),
            f2(y1),
            orange.ink,
            f2(y0),
            f2(y1),
            orange.ink,
            f2(y0 + 1.1),
            f2(y1 + 1.1),
            amber.pale,
            f2(y0 + 1.1),
            f2(y1 + 1.1),
            amber.pale,
        );
    }
    let bowl = rounded_poly(&[(31.2, 26.4), (54.4, 26.4), (42.8, 42.2)], 1.6);
    let drink = rounded_poly(&[(34.2, 29.6), (51.4, 29.6), (42.8, 40.2)], 1.1);
    let stem = rr(41.4, 40.6, 2.8, 12.6, 1.2);
    let foot = rr(35.0, 52.8, 15.6, 3.6, 1.8);
    let glass_g = silver_metal("hbg");
    let bowl_rim = inner_top_rim("hbgb", &bowl, "#ffffff", 0.50, 1.3, None);
    let bowl_cnt = subtle_contour_stroke("hbgb", &bowl, gr::MID_DARK, 0.14, 0.34, 0.8, None);
    let foot_cnt = subtle_contour_stroke("hbgf", &foot, gr::MID_DARK, 0.14, 0.34, 0.75, None);
    let drink_g = vgrad("hbd", &teal.light, &teal.deep);
    let garnish = satin_shape(
        "hbk",
        &circ(51.2, 26.0, 2.8),
        &pink.light,
        &pink.deep,
        &pink.ink,
    );
    format!(
        r#"<defs><clipPath id="cphb"><path d="{FRUIT}"/></clipPath></defs>{shadow}{crown_s}{fruit_g}<path d="{FRUIT}" fill="url(#hbp)"/><g clip-path="url(#cphb)">{hatch}<path d="{bowl}" fill="{oink}" opacity="0.30" transform="translate(-1.8 1.5)"/><path d="{stem}" fill="{oink}" opacity="0.26" transform="translate(-1.6 1.2)"/></g>{fruit_rim}{fruit_cnt}{glass_g}{drink_g}<path d="{stem}" fill="url(#hbg)"/><path d="{foot}" fill="url(#hbg)"/>{foot_cnt}<path d="{bowl}" fill="url(#hbg)"/>{bowl_rim}{bowl_cnt}<path d="{drink}" fill="url(#hbd)"/><path d="M34.8 29.8H50.8" stroke="{tpale}" stroke-opacity="0.65" stroke-width="1.2" stroke-linecap="round"/>{garnish}"#,
        oink = orange.ink,
        tpale = teal.pale,
    )
}

fn shotcut() -> String {
    let teal = Tones::app("teal");
    let left_strip = rounded_poly(&[(6.0, 16.5), (30.2, 16.5), (27.4, 48.0), (6.0, 48.0)], 3.2);
    let right_strip = rounded_poly(
        &[(36.6, 16.5), (58.0, 16.5), (58.0, 48.0), (33.8, 48.0)],
        3.2,
    );
    let blade = rounded_poly(
        &[(31.5, 10.5), (35.8, 10.5), (32.5, 53.5), (28.2, 53.5)],
        1.6,
    );
    let shadow = ground_shadow("shot", 32.0, 55.2, 22.5, 2.0, 0.22);
    let left_s = satin_shape("shotl", &left_strip, &teal.base, &teal.ink, &teal.ink);
    let right_s = satin_shape("shotr", &right_strip, &teal.light, &teal.deep, &teal.ink);
    let blade_s = silver_metal("shotb")
        + &format!(r#"<path d="{blade}" fill="url(#shotb)"/>"#)
        + &inner_top_rim("shotb", &blade, "#ffffff", 0.45, 1.3, None)
        + &subtle_contour_stroke("shotb", &blade, gr::MID_DARK, 0.14, 0.30, 0.75, None);
    let mut holes = String::new();
    for x in [10.0, 18.0, 40.5, 48.5] {
        for y in [19.5, 42.0] {
            let h = rr(x, y, 4.4, 3.0, 1.0);
            let _ = write!(
                holes,
                r#"<path d="{h}" fill="{}" opacity="0.72"/>"#,
                teal.pale
            );
        }
    }
    format!("{shadow}{left_s}{right_s}{holes}{blade_s}")
}

fn pulseeffects() -> String {
    let blue = Tones::app("blue");
    let disc = circ(32.0, 32.0, 25.5);
    let shadow = ground_shadow("peq", 32.0, 58.6, 17.5, 1.9, 0.22);
    let disc_g = vgrad3("peqd", &blue.light, &blue.base, &blue.deep);
    let disc_rim = inner_top_rim("peqd", &disc, "#ffffff", 0.36, 1.5, None);
    let disc_cnt = subtle_contour_stroke("peqd", &disc, &blue.ink, 0.10, 0.28, 0.75, None);
    let knob_g = vgrad3("peqk", "#ffffff", gr::HI, gr::PAGE);
    let mut sliders = String::new();
    for (idx, (cx, knob_y)) in [(21.0_f64, 25.0_f64), (32.0, 37.0), (43.0, 29.0)]
        .into_iter()
        .enumerate()
    {
        let groove = rr(cx - 1.8, 17.0, 3.6, 30.0, 1.8);
        let active = rr(cx - 1.8, knob_y, 3.6, 47.0 - knob_y, 1.8);
        let knob = circ(cx, knob_y, 4.4);
        let knob_id = format!("peqk{idx}");
        let knob_cnt = subtle_contour_stroke(&knob_id, &knob, &blue.ink, 0.10, 0.28, 0.75, None);
        let _ = write!(
            sliders,
            r#"<path d="{groove}" fill="{ink}" opacity="0.42"/><path d="{active}" fill="{pale}" opacity="0.86"/><path d="{knob}" fill="{ink}" opacity="0.30" transform="translate(0 1.3)"/><path d="{knob}" fill="url(#peqk)"/>{knob_cnt}"#,
            ink = blue.ink,
            pale = blue.pale,
        );
    }
    format!(
        r#"{shadow}{disc_g}{knob_g}<path d="{disc}" fill="url(#peqd)"/>{disc_rim}{disc_cnt}{sliders}"#
    )
}

fn helvum() -> String {
    const TEAL_CABLE: &str = "M19.6 26.8C32.4 26.8 31.6 43.2 44.4 43.2";
    const AMBER_CABLE: &str = "M19.6 43.2C32.4 43.2 31.6 26.8 44.4 26.8";
    let teal = Tones::app("teal");
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let left_mod = rr(5.4, 11.2, 14.6, 41.6, 4.2);
    let right_mod = rr(44.0, 11.2, 14.6, 41.6, 4.2);
    let left_hdr = rr(8.2, 14.4, 9.0, 3.6, 1.8);
    let right_hdr = rr(46.8, 14.4, 9.0, 3.6, 1.8);
    let shadow = ground_shadow("hlv", 32.0, 54.6, 23.0, 2.0, 0.22);
    let left_s = satin_shape("hlvl", &left_mod, gr::DEEP, gr::INK, gr::INK);
    let right_s = satin_shape("hlvr", &right_mod, gr::DEEP, gr::INK, gr::INK);
    let jack_g = silver_metal("hlvj");
    let teal_g = dgrad("hlvt", &teal.light, &teal.base);
    let warm_g = dgrad("hlvo", &amber.light, &orange.base);
    let mut jacks = String::new();
    for (cx, cy, core) in [
        (19.6, 26.8, teal.light.as_str()),
        (19.6, 43.2, amber.light.as_str()),
        (44.4, 26.8, orange.base.as_str()),
        (44.4, 43.2, teal.base.as_str()),
    ] {
        let _ = write!(
            jacks,
            r#"<circle cx="{}" cy="{}" r="3.8" fill="url(#hlvj)" stroke="{}" stroke-width="0.9"/><circle cx="{}" cy="{}" r="1.7" fill="{core}"/>"#,
            f2(cx),
            f2(cy),
            gr::INK,
            f2(cx),
            f2(cy),
        );
    }
    let labels = line(
        "M8.8 26.8H13.4M8.8 43.2H13.4M50.6 26.8H55.2M50.6 43.2H55.2",
        gr::LIGHT,
        1.5,
        "round",
    );
    format!(
        r##"{shadow}{left_s}{right_s}{jack_g}{teal_g}{warm_g}<path d="{left_hdr}" fill="{teal_b}"/><path d="{right_hdr}" fill="{orange_b}"/><g opacity="0.42">{labels}</g><path d="{TEAL_CABLE}" fill="none" stroke="#000000" stroke-opacity="0.22" stroke-width="4.4" stroke-linecap="round" transform="translate(0 1.4)"/>{}<path d="{TEAL_CABLE}" fill="none" stroke="url(#hlvt)" stroke-width="3.4" stroke-linecap="round"/><path d="{TEAL_CABLE}" fill="none" stroke="{teal_p}" stroke-opacity="0.45" stroke-width="1.0" stroke-linecap="round" transform="translate(0 -0.6)"/><path d="{AMBER_CABLE}" fill="none" stroke="#000000" stroke-opacity="0.34" stroke-width="5.2" stroke-linecap="round" transform="translate(0 1.8)"/>{}<path d="{AMBER_CABLE}" fill="none" stroke="url(#hlvo)" stroke-width="3.4" stroke-linecap="round"/><path d="{AMBER_CABLE}" fill="none" stroke="{amber_p}" stroke-opacity="0.45" stroke-width="1.0" stroke-linecap="round" transform="translate(0 -0.6)"/>{jacks}"##,
        line(TEAL_CABLE, gr::INK, 5.0, "round"),
        line(AMBER_CABLE, gr::INK, 5.0, "round"),
        teal_b = teal.base,
        orange_b = orange.base,
        teal_p = teal.pale,
        amber_p = amber.pale,
    )
}

fn kmix() -> String {
    let green = Tones::app("green");
    let top_deck = rr(6.0, 11.5, 52.0, 35.0, 5.5);
    let lip = rr(6.0, 42.0, 52.0, 10.5, 4.0);
    let shadow = ground_shadow("kmix", 32.0, 54.6, 23.0, 2.0, 0.22);
    let lip_s = satin_shape("kmixl", &lip, gr::DEEP, gr::INK, gr::INK);
    let deck_s = silver_metal("kmixd")
        + &format!(r#"<path d="{top_deck}" fill="url(#kmixd)"/>"#)
        + &inner_top_rim("kmixd", &top_deck, "#ffffff", 0.45, 1.5, None)
        + &subtle_contour_stroke("kmixd", &top_deck, gr::MID_DARK, 0.12, 0.28, 0.75, None);
    let knob_g = dark_metal("kmixk");
    let mut channels = String::new();
    for (cx, ky) in [(16.5, 22.0), (32.0, 31.0), (47.5, 25.0)] {
        let slot = rr(cx - 1.5, 16.5, 3.0, 23.5, 1.5);
        let cap = rr(cx - 4.4, ky - 2.4, 8.8, 4.8, 1.8);
        let _ = write!(
            channels,
            r#"<path d="{slot}" fill="{}"/><path d="{cap}" fill="url(#kmixk)"/><path d="M{} {}H{}" stroke="{}" stroke-width="1.1" stroke-linecap="round"/><circle cx="{}" cy="47.2" r="2.6" fill="{}"/>"#,
            gr::INK,
            f2(cx - 2.6),
            f2(ky),
            f2(cx + 2.6),
            gr::HI,
            f2(cx),
            gr::PAGE,
        );
        for tick_y in [21.0, 25.5, 30.0, 34.5] {
            let color = if tick_y >= ky { &green.base } else { gr::BASE };
            let _ = write!(
                channels,
                r#"<path d="M{} {}H{}" stroke="{color}" stroke-width="1.4" stroke-linecap="round"/>"#,
                f2(cx + 4.8),
                f2(tick_y),
                f2(cx + 7.2),
            );
        }
    }
    format!("{shadow}{lip_s}{deck_s}{knob_g}{channels}")
}

fn ardour() -> String {
    let pink = Tones::app("pink");
    let orange = Tones::app("orange");
    let tri = rounded_poly(&[(32.0, 6.2), (59.0, 54.8), (5.0, 54.8)], 3.8);
    let shadow = ground_shadow("ard", 32.0, 56.8, 21.5, 2.0, 0.22);
    let tri_g = vgrad3("ardt", &orange.light, &pink.base, &pink.deep);
    let tri_rim = inner_top_rim("ardt", &tri, "#ffffff", 0.36, 1.5, None);
    let tri_cnt = subtle_contour_stroke("ardt", &tri, &pink.ink, 0.10, 0.30, 0.75, None);
    let wave_g = vgrad("ardw", "#ffffff", &pink.pale);
    let heights = [4.4_f64, 8.4, 13.6, 19.0, 24.4, 19.0, 13.6, 8.4, 4.4];
    let mut bars = String::new();
    for (idx, peak) in (0_u8..).zip(heights) {
        let bx = 14.0 + f64::from(idx) * 4.5;
        let bar = rr(bx - 1.2, 54.8 - peak, 2.4, peak, 1.2);
        let _ = write!(
            bars,
            r#"<path d="{bar}" fill="{ink}" opacity="0.24" transform="translate(0 0.8)"/><path d="{bar}" fill="url(#ardw)"/>"#,
            ink = pink.ink,
        );
    }
    format!(
        r#"<defs><clipPath id="cpard"><path d="{tri}"/></clipPath></defs>{shadow}{tri_g}{wave_g}<path d="{tri}" fill="url(#ardt)"/><g clip-path="url(#cpard)">{bars}</g>{tri_rim}{tri_cnt}"#
    )
}

fn reaper() -> String {
    const PICK: &str = concat!(
        "M32.0 7.0",
        "C44.5 7.0 55.0 11.4 55.0 21.2",
        "C55.0 34.4 44.2 52.8 34.4 56.5",
        "C32.8 57.1 31.2 57.1 29.6 56.5",
        "C19.8 52.8 9.0 34.4 9.0 21.2",
        "C9.0 11.4 19.5 7.0 32.0 7.0Z",
    );
    const LEFT_LOBE: &str = "M9.0 19.4L13.8 19.4C24.4 24.4 34.8 34.2 32.0 56.8L9.0 56.8Z";
    const TOP_CREST: &str = "M9.0 7.0H55.0V16.6C44.0 13.0 25.0 13.2 13.8 19.4L9.0 19.4Z";
    const S_CURVE: &str = "M13.8 19.4C24.4 24.4 34.8 34.2 32.0 54.8";
    const BROW_ARC: &str = "M13.8 19.4Q31.6 12.2 52.2 16.4";
    let green = Tones::app("green");
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let blue = Tones::app("blue");
    let shadow = ground_shadow("reap", 32.0, 58.6, 15.0, 1.9, 0.22);
    let right_g = dgrad("reapr", &amber.light, &orange.deep);
    let left_g = vgrad("reapl", &green.light, &green.deep);
    let top_g = vgrad("reapt", &blue.light, &blue.base);
    let rim = inner_top_rim("reap", PICK, "#ffffff", 0.38, 1.5, None);
    let contour = subtle_contour_stroke("reap", PICK, &orange.ink, 0.10, 0.28, 0.75, None);
    format!(
        r##"<defs><clipPath id="cpreap"><path d="{PICK}"/></clipPath></defs>{shadow}{right_g}{left_g}{top_g}<g clip-path="url(#cpreap)"><path d="{PICK}" fill="url(#reapr)"/><path d="{LEFT_LOBE}" fill="url(#reapl)"/><path d="{TOP_CREST}" fill="url(#reapt)"/><g opacity="0.22" transform="translate(0 0.8)"><path d="{S_CURVE}" fill="none" stroke="{ink}" stroke-width="3.6" stroke-linecap="round"/><path d="{BROW_ARC}" fill="none" stroke="{ink}" stroke-width="3.4" stroke-linecap="round"/></g><path d="{S_CURVE}" fill="none" stroke="#ffffff" stroke-width="3.4" stroke-linecap="round"/><path d="{BROW_ARC}" fill="none" stroke="#ffffff" stroke-width="3.2" stroke-linecap="round"/></g>{rim}{contour}"##,
        ink = orange.ink,
    )
}

fn musescore() -> String {
    const WAVE: &str = concat!(
        "M17.2 41.2V30.0A4.8 4.8 0 0 1 26.8 30.0V41.2",
        "M26.8 30.0A4.8 4.8 0 0 1 36.4 30.0V36.0A5.2 5.2 0 0 0 46.8 36.0V32.2",
    );
    let blue = Tones::app("blue");
    let disc = circ(32.0, 32.0, 25.5);
    let shadow = ground_shadow("muse", 32.0, 58.5, 18.0, 1.9, 0.22);
    let base = satin_shape("muse", &disc, &blue.light, &blue.deep, &blue.ink);
    let mark_g = vgrad("musem", "#ffffff", &blue.pale);
    format!(
        r#"{shadow}{base}{mark_g}<circle cx="32" cy="32" r="21.8" fill="none" stroke="{pale}" stroke-opacity="0.18" stroke-width="1.0"/><g opacity="0.28" transform="translate(0 1.2)"><path d="{WAVE}" fill="none" stroke="{ink}" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="39.4" cy="23.6" r="1.85" fill="{ink}"/><circle cx="44.6" cy="23.6" r="1.85" fill="{ink}"/></g><path d="{WAVE}" fill="none" stroke="url(#musem)" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="39.4" cy="23.6" r="1.85" fill="url(#musem)"/><circle cx="44.6" cy="23.6" r="1.85" fill="url(#musem)"/>"#,
        pale = blue.pale,
        ink = blue.ink,
    )
}

fn mixxx() -> String {
    let pink = Tones::app("pink");
    let blue = Tones::app("blue");
    let deck = rr(5.2, 12.2, 53.6, 39.6, 5.6);
    let shadow = ground_shadow("mixx", 32.0, 53.8, 23.5, 2.0, 0.24);
    let deck_s = satin_shape("mixxd", &deck, gr::DEEP, gr::INK, gr::INK);
    let plat_g = silver_metal("mixxp");
    let left_well = circ(16.0, 30.8, 9.6);
    let right_well = circ(48.0, 30.8, 9.6);
    let left_platter = circ(16.0, 30.8, 8.4);
    let right_platter = circ(48.0, 30.8, 8.4);
    let left_grooves = vinyl_grooves(16.0, 30.8, &[6.6, 4.9, 3.3], gr::MID_DARK, 0.34);
    let right_grooves = vinyl_grooves(48.0, 30.8, &[6.6, 4.9, 3.3], gr::MID_DARK, 0.34);
    let left_arc = arc_band(16.0, 30.8, 9.0, 1.5, 138.0, 272.0);
    let right_arc = arc_band(48.0, 30.8, 9.0, 1.5, 268.0, 402.0);
    let mixer = rr(27.0, 15.6, 10.0, 24.4, 2.2);
    let left_slot = rr(29.0, 22.8, 1.6, 14.8, 0.8);
    let right_slot = rr(33.4, 22.8, 1.6, 14.8, 0.8);
    let left_cap = rr(27.9, 26.4, 3.8, 2.4, 0.8);
    let right_cap = rr(32.3, 31.6, 3.8, 2.4, 0.8);
    let cross_slot = rr(22.6, 44.2, 18.8, 2.2, 1.1);
    let cross_cap = rr(30.4, 42.6, 3.2, 5.4, 1.0);
    let left_meter = rr(9.8, 15.8, 12.4, 2.2, 1.1);
    let left_fill = rr(9.8, 15.8, 7.6, 2.2, 1.1);
    let right_meter = rr(41.8, 15.8, 12.4, 2.2, 1.1);
    let right_fill = rr(46.6, 15.8, 7.6, 2.2, 1.1);
    let pads = [
        (rr(9.2, 43.4, 4.2, 3.2, 0.9), pink.base.as_str()),
        (rr(14.8, 43.4, 4.2, 3.2, 0.9), gr::MID_DARK),
        (rr(45.0, 43.4, 4.2, 3.2, 0.9), gr::MID_DARK),
        (rr(50.6, 43.4, 4.2, 3.2, 0.9), blue.base.as_str()),
    ];
    let mut pad_svg = String::new();
    for (path, color) in pads {
        let _ = write!(pad_svg, r#"<path d="{path}" fill="{color}"/>"#);
    }
    format!(
        r#"{shadow}{deck_s}{plat_g}<path d="{left_meter}" fill="{ink}"/><path d="{left_fill}" fill="{cue_l}"/><path d="{right_meter}" fill="{ink}"/><path d="{right_fill}" fill="{cue_r}"/><path d="{left_well}" fill="{ink}"/><path d="{right_well}" fill="{ink}"/><path d="{left_platter}" fill="url(#mixxp)"/><path d="{right_platter}" fill="url(#mixxp)"/>{left_grooves}{right_grooves}<path d="{left_arc}" fill="{cue_l}"/><path d="{right_arc}" fill="{cue_r}"/><circle cx="16.0" cy="30.8" r="1.6" fill="{base}"/><circle cx="16.0" cy="30.8" r="0.7" fill="{ink}"/><circle cx="48.0" cy="30.8" r="1.6" fill="{base}"/><circle cx="48.0" cy="30.8" r="0.7" fill="{ink}"/><path d="{mixer}" fill="{ink}" opacity="0.58"/><circle cx="29.8" cy="19.0" r="1.4" fill="{light}"/><circle cx="34.2" cy="19.0" r="1.4" fill="{light}"/><path d="{left_slot}" fill="{ink}"/><path d="{right_slot}" fill="{ink}"/><path d="{left_cap}" fill="{hi}"/><path d="{right_cap}" fill="{hi}"/><path d="{cross_slot}" fill="{ink}"/><path d="M26.0 47.6V48.8M32.0 47.6V48.8M38.0 47.6V48.8" stroke="{light}" stroke-opacity="0.42" stroke-width="0.9" stroke-linecap="round"/><path d="{cross_cap}" fill="{hi}"/><path d="M32.0 43.6V47.0" stroke="{mid_dark}" stroke-width="0.9" stroke-linecap="round"/>{pad_svg}"#,
        ink = gr::INK,
        mid_dark = gr::MID_DARK,
        base = gr::BASE,
        light = gr::LIGHT,
        hi = gr::HI,
        cue_l = pink.light,
        cue_r = blue.light,
    )
}

fn picard() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let violet = Tones::app("violet");
    let disc = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("pic", 32.0, 58.6, 17.5, 1.9, 0.22);
    let left_g = vgrad("picl", &amber.light, &orange.base);
    let right_g = vgrad("picr", &violet.light, &violet.deep);
    let rim = inner_top_rim("pic", &disc, "#ffffff", 0.34, 1.5, None);
    let contour = subtle_contour_stroke("pic", &disc, &violet.ink, 0.12, 0.30, 0.75, None);
    let tag = rounded_poly(
        &[
            (22.0, 24.5),
            (37.0, 24.5),
            (44.5, 32.0),
            (37.0, 39.5),
            (22.0, 39.5),
        ],
        2.6,
    );
    let tag_s = silver_metal("pict")
        + &format!(r#"<path d="{tag}" fill="url(#pict)"/>"#)
        + &subtle_contour_stroke("pict", &tag, gr::INK, 0.14, 0.30, 0.75, None);
    format!(
        r#"<defs><clipPath id="cppic"><path d="{disc}"/></clipPath></defs>{shadow}{left_g}{right_g}<g clip-path="url(#cppic)"><path d="M5 5H32V59H5Z" fill="url(#picl)"/><path d="M32 5H59V59H32Z" fill="url(#picr)"/><path d="M32 6V58" stroke="{ink}" stroke-opacity="0.22" stroke-width="1.2"/></g>{rim}{contour}<path d="{tag}" fill="{ink}" opacity="0.28" transform="translate(0 1.1)"/>{tag_s}<circle cx="37.2" cy="32.0" r="2.4" fill="{vdeep}"/><path d="M26.5 29.2V34.8M30.0 27.5V36.5M33.5 30.2V33.8" stroke="{oink}" stroke-width="1.8" stroke-linecap="round"/>"#,
        ink = gr::INK,
        vdeep = violet.deep,
        oink = orange.ink,
    )
}
