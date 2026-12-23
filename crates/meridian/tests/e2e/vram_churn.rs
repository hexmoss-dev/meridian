//! Journey 4: Automated open/close/resize/Overview/theme/glass VRAM churn
//! verifying `meridian -j gpu-memory` returns close to baseline after idle TTL
//! with zero unbounded texture leaks.

use std::time::Duration;

use meridian_config::groups::{Appearance, Glass, Style};
use meridian_testing::{Session, wait_until};

use super::harness::{E2eSession, gpu_memory, meridian_json, with_gradient_wallpaper, without_gpu};

const CHURN_CYCLES: usize = 8;
// Exceeds both Panes::SPARE_FOR (30 s) and meridian-vulkan's Heap/Staging
// SPARE_FOR (30 s) so dropped backdrops and emptied blocks expire at idle.
const IDLE_TTL_TIMEOUT: Duration = Duration::from_secs(70);
// Headroom for steady-state font/icon atlas warmth across theme switches,
// while strictly rejecting per-cycle leaked backdrops or snapshots.
const MIN_HELD_SLACK_BYTES: u64 = 8 * 1024 * 1024;
const MIN_SPARE_SLACK_BYTES: u64 = 16 * 1024 * 1024;

fn run_churn_cycle(e2e: &mut E2eSession, cycle: usize) {
    let app_id = format!("org.hexmoss.meridian.E2eChurn{cycle}");
    let title = format!("Churn {cycle}");
    let win = e2e.spawn_toolkit_app(&app_id, &title, 620, 440);

    {
        let compositor = e2e.session.compositor();
        compositor.resize_window(win.id, 760, 520);
        compositor.settle();
        compositor.resize_window(win.id, 460, 380);
        compositor.settle();

        meridian_json(&e2e.session, &["overview", "on"]);
        wait_until("overview active during churn", || {
            compositor.overview_shown()
        });
        compositor.settle();
        meridian_json(&e2e.session, &["overview", "off"]);
        wait_until("overview closed during churn", || {
            !compositor.overview_shown()
        });
        compositor.settle();

        let next_style = if cycle.is_multiple_of(2) {
            Style::Dark
        } else {
            Style::Light
        };
        e2e.session
            .config()
            .update(|appearance: &mut Appearance| appearance.style = next_style)
            .expect("theme updated during churn");
        compositor.settle();

        if cycle.is_multiple_of(3) {
            e2e.session
                .config()
                .update(|glass: &mut Glass| glass.enabled = false)
                .expect("glass disabled during churn");
            compositor.settle();
            e2e.session
                .config()
                .update(|glass: &mut Glass| glass.enabled = true)
                .expect("glass re-enabled during churn");
            compositor.settle();
        }
    }

    e2e.close_last_toolkit_app(win.id);
}

#[test]
fn long_run_vram_churn_returns_to_baseline() {
    let builder = with_gradient_wallpaper(Session::builder().size(1280, 800).glass().light());
    let mut e2e = E2eSession::start(builder, false, true);

    // Let steady-state shell + settings settle before measuring baseline VRAM.
    let settings = e2e.settings_window();
    e2e.session.compositor().move_window(settings.id, 40, 48);
    e2e.session.compositor().settle();
    let baseline = gpu_memory(&e2e.session);

    for cycle in 0..CHURN_CYCLES {
        run_churn_cycle(&mut e2e, cycle);
    }

    // Restore initial theme and glass state, then wait for idle spare TTL expiry.
    e2e.session
        .config()
        .update(|appearance: &mut Appearance| appearance.style = Style::Light)
        .expect("light style restored");
    e2e.session
        .config()
        .update(|glass: &mut Glass| glass.enabled = true)
        .expect("glass enabled restored");
    e2e.session.compositor().settle();

    if without_gpu() {
        e2e.check_children_alive();
        return;
    }

    let allowed_held = baseline
        .total_held_bytes()
        .saturating_add((baseline.total_held_bytes() / 5).max(MIN_HELD_SLACK_BYTES));
    let allowed_spare = baseline
        .spare_bytes
        .saturating_add((baseline.spare_bytes / 2).max(MIN_SPARE_SLACK_BYTES));

    // Leave the compositor genuinely idle so its own kept_until timer expires
    // spare backdrops and emptied Vulkan heap blocks after SPARE_FOR.
    // Live shared heap blocks keep unused slack in spare_bytes while shell and
    // settings remain open, so spare_bytes converges near baseline instead of 0.
    let mut settled = gpu_memory(&e2e.session);
    let deadline = std::time::Instant::now() + IDLE_TTL_TIMEOUT;
    while !(settled.total_held_bytes() <= allowed_held
        && settled.spare_bytes <= allowed_spare
        && settled.glass_textures() <= baseline.glass_textures() + 4
        && settled.bucket_textures("snapshot") == 0)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "GPU memory did not return near baseline after {CHURN_CYCLES} churn cycles: \
             baseline held={} spare={} ({:?}); after held={} spare={} ({:?})",
            baseline.total_held_bytes(),
            baseline.spare_bytes,
            baseline.held,
            settled.total_held_bytes(),
            settled.spare_bytes,
            settled.held,
        );
        std::thread::sleep(Duration::from_millis(250));
        settled = gpu_memory(&e2e.session);
    }

    assert!(settled.total_held_bytes() <= allowed_held);
    assert!(settled.spare_bytes <= allowed_spare);
    assert!(settled.glass_textures() <= baseline.glass_textures() + 4);
    assert_eq!(settled.bucket_textures("snapshot"), 0);

    e2e.check_children_alive();
}
