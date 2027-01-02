//! Journey 1: Multi-process Appearance & Glass round-trip across
//! `meridian-settings` -> `meridian-config` -> `xdg-desktop-portal-meridian`
//! -> compositor -> `meridian-shell` -> real `meridian-toolkit` client window.

use meridian_config::groups;
use meridian_testing::{Role, Session, WindowInfo, wait_until};

use super::harness::{
    E2eSession, PortalObserver, along, claim_portal_desktop, gpu_memory, mean_brightness,
    meridian_json, owned_as, portal_read, region_diff_count, with_gradient_wallpaper, without_gpu,
};

const TALL_SETTINGS_HEIGHT: i32 = 2150;
const APPEARANCE_NS: &str = "org.freedesktop.appearance";
const MERIDIAN_APPEARANCE_NS: &str = "org.hexmoss.meridian.appearance";
const MERIDIAN_GLASS_NS: &str = "org.hexmoss.meridian.glass";
const MERIDIAN_SURFACES_NS: &str = "org.hexmoss.meridian.surfaces";

fn verify_dark_light_round_trip(
    e2e: &E2eSession,
    client: &WindowInfo,
    observer: Option<&PortalObserver>,
) {
    let compositor = e2e.session.compositor();
    let client_body = (client.x + 260, client.y + 120, 220, 220);
    let top_bar = (600, 4, 400, 24);
    let light_shot = compositor.screenshot();
    let light_client_luma = mean_brightness(&light_shot, client_body);
    let light_bar_luma = mean_brightness(&light_shot, top_bar);

    if let Some(obs) = observer {
        obs.clear();
    }
    e2e.click_settings(Role::Button, "Dark");
    wait_until("config switched to dark", || {
        e2e.session.config().get::<groups::Appearance>().style == groups::Style::Dark
    });
    wait_until("compositor CLI reports dark style", || {
        meridian_json(&e2e.session, &["style"])["style"] == "dark"
    });
    if let Some(obs) = observer {
        obs.wait_setting(APPEARANCE_NS, "color-scheme", |val| {
            owned_as::<u32>(val) == Some(1)
        });
    }
    wait_until("client window and shell bar darken", || {
        let shot = compositor.screenshot();
        mean_brightness(&shot, client_body) + 20.0 < light_client_luma
            && mean_brightness(&shot, top_bar) + 15.0 < light_bar_luma
    });

    if let Some(obs) = observer {
        obs.clear();
    }
    e2e.click_settings(Role::Button, "Light");
    wait_until("config switched back to light", || {
        e2e.session.config().get::<groups::Appearance>().style == groups::Style::Light
    });
    wait_until("compositor CLI reports light style", || {
        meridian_json(&e2e.session, &["style"])["style"] == "light"
    });
    if let Some(obs) = observer {
        obs.wait_setting(APPEARANCE_NS, "color-scheme", |val| {
            owned_as::<u32>(val) == Some(2)
        });
    }
    wait_until("client window brightens back to light", || {
        let shot = compositor.screenshot();
        mean_brightness(&shot, client_body) + 10.0 >= light_client_luma
    });
}

fn verify_accent_and_surface_tint(e2e: &E2eSession, observer: Option<&PortalObserver>) {
    if let Some(obs) = observer {
        obs.clear();
    }
    e2e.click_settings(Role::Button, "Slate");
    wait_until("accent set to Slate in config", || {
        e2e.session.config().get::<groups::Appearance>().accent == groups::Accent::Slate
    });
    if let Some(obs) = observer {
        obs.wait_setting(APPEARANCE_NS, "accent-color", |_| true);
    }

    if let Some(obs) = observer {
        obs.clear();
    }
    let tint_slider = e2e.settings_view(&[], Role::Slider, "Surface Tint Strength");
    e2e.click_at(along(&tint_slider, 0.97));
    wait_until("surface tint strength > 0.9 in config", || {
        e2e.session.config().get::<groups::Surfaces>().tint_strength > 0.9
    });
    if let Some(obs) = observer {
        obs.wait_setting(MERIDIAN_SURFACES_NS, "tint-strength", |val| {
            owned_as::<f64>(val).is_some_and(|strength| strength > 0.9)
        });
    }
}

fn verify_glass_controls(e2e: &E2eSession, client: &WindowInfo, observer: Option<&PortalObserver>) {
    let compositor = e2e.session.compositor();
    let sidebar_rect = (client.x + 16, client.y + 80, 140, 260);

    e2e.click_settings(Role::Button, "Glass");
    if let Some(obs) = observer {
        obs.clear();
    }
    e2e.click_settings(Role::ToggleButton, "Glass");
    wait_until("glass.enabled = true in config", || {
        e2e.session.config().get::<groups::Glass>().enabled
    });
    if let Some(obs) = observer {
        obs.wait_setting(MERIDIAN_GLASS_NS, "enabled", |val| {
            owned_as::<bool>(val) == Some(true)
        });
    }
    compositor.settle();
    let with_glass_shot = compositor.screenshot();

    if !without_gpu() {
        wait_until("glass GPU memory allocated when enabled", || {
            gpu_memory(&e2e.session).glass_textures() > 0
        });
    }

    if let Some(obs) = observer {
        obs.clear();
    }
    let clarity = e2e.settings_view(&[], Role::Slider, "App Clarity");
    e2e.click_at(along(&clarity, 0.97));
    wait_until("glass.apps_clarity > 0.9 in config", || {
        e2e.session.config().get::<groups::Glass>().apps_clarity > 0.9
    });
    if let Some(obs) = observer {
        obs.wait_setting(MERIDIAN_GLASS_NS, "apps-clarity", |val| {
            owned_as::<f64>(val).is_some_and(|value| value > 0.9)
        });
    }

    if let Some(obs) = observer {
        obs.clear();
    }
    e2e.click_settings(Role::ToggleButton, "App Glass");
    wait_until("glass.apps = false in config", || {
        !e2e.session.config().get::<groups::Glass>().apps
    });
    if let Some(obs) = observer {
        obs.wait_setting(MERIDIAN_GLASS_NS, "apps", |val| {
            owned_as::<bool>(val) == Some(false)
        });
    }
    wait_until("client sidebar reflects app glass disabled", || {
        let shot = compositor.screenshot();
        region_diff_count(&with_glass_shot, &shot, sidebar_rect, 8) > 200
    });
    e2e.click_settings(Role::ToggleButton, "App Glass");
    wait_until("glass.apps restored to true", || {
        e2e.session.config().get::<groups::Glass>().apps
    });
    compositor.tap("Escape");
    compositor.settle();
}

fn verify_corners_and_glass_vram_release(e2e: &E2eSession, observer: Option<&PortalObserver>) {
    let compositor = e2e.session.compositor();
    e2e.click_settings(Role::Button, "Corners");
    if let Some(obs) = observer {
        obs.clear();
    }
    let corners = e2e.settings_view(&[], Role::Slider, "Corner Size");
    e2e.click_at(along(&corners, 0.97));
    wait_until("appearance.corners = Largest in config", || {
        e2e.session.config().get::<groups::Appearance>().corners == groups::Corners::Largest
    });
    if let Some(obs) = observer {
        obs.wait_setting(MERIDIAN_APPEARANCE_NS, "corners", |_| true);
    }
    compositor.tap("Escape");
    compositor.settle();

    e2e.click_settings(Role::Button, "Glass");
    if let Some(obs) = observer {
        obs.clear();
    }
    e2e.click_settings(Role::ToggleButton, "Glass");
    wait_until("glass.enabled = false in config", || {
        !e2e.session.config().get::<groups::Glass>().enabled
    });
    if let Some(obs) = observer {
        obs.wait_setting(MERIDIAN_GLASS_NS, "enabled", |val| {
            owned_as::<bool>(val) == Some(false)
        });
    }
    wait_until("glass GPU memory released when disabled", || {
        let mem = gpu_memory(&e2e.session);
        mem.glass_textures() == 0 && mem.glass_bytes() == 0
    });
}

#[test]
fn appearance_and_glass_round_trip() {
    let builder = with_gradient_wallpaper(Session::builder().size(1600, 2200).accessible().light());
    let mut e2e = E2eSession::start(builder, true, true);

    let settings = e2e.settings_window();
    e2e.session.compositor().move_window(settings.id, 0, 0);
    e2e.session
        .compositor()
        .resize_window(settings.id, 920, TALL_SETTINGS_HEIGHT);
    e2e.open_settings_page("appearance");

    let client = e2e.spawn_toolkit_app("org.hexmoss.meridian.E2eAppearance", "Glass App", 620, 480);
    let compositor = e2e.session.compositor();
    compositor.move_window(client.id, 960, 120);
    compositor.focus(settings.id);
    compositor.settle();
    let client = compositor.window(client.id);

    let bus_conn = e2e.session.session_bus().connect();
    let observer = e2e.has_portal().then(|| {
        claim_portal_desktop(&bus_conn);
        let initial = portal_read(&bus_conn, APPEARANCE_NS, "color-scheme");
        assert_eq!(initial.as_ref().and_then(owned_as::<u32>), Some(2));
        PortalObserver::subscribe(&bus_conn)
    });

    verify_dark_light_round_trip(&e2e, &client, observer.as_ref());
    verify_accent_and_surface_tint(&e2e, observer.as_ref());
    verify_glass_controls(&e2e, &client, observer.as_ref());
    verify_corners_and_glass_vram_release(&e2e, observer.as_ref());

    e2e.check_children_alive();
}
