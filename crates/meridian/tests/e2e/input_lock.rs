//! Journey 3: Multi-process global shortcuts, opt-in clipboard history
//! (`Super+V`), screenshot capture output, on-screen keyboard text entry, and
//! lock screen unlock flow.

use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use meridian_config::groups::{Keyboard, KeysMode, Panel, Privacy};
use meridian_testing::{
    Client, Copier, Fake, KeyAction, LayerInfo, Paster, Session, Switch, Window, close_to,
    wait_until,
};

use super::harness::{E2eSession, decode_png, wait_for_png_count, workspace_bin, write_user_dirs};

const CARD_DARK: [u8; 3] = [0x2b, 0x32, 0x32];
const HISTORY_POINTER: (i32, i32) = (260, 240);
const GREEN: u32 = 0x00ff00;
const LOCK_PASSWORD: &str = "e2e-secret";
const PAM_WRAPPER: &str = "libpam_wrapper.so";

fn green_pixel_count(rgba: &[u8]) -> usize {
    rgba.chunks(4)
        .filter(|px| px[0] < 40 && px[1] > 215 && px[2] < 40)
        .count()
}

fn history_card_shown(session: &Session) -> bool {
    let shot = session.compositor().screenshot();
    close_to(
        shot.pixel(HISTORY_POINTER.0 + 15, HISTORY_POINTER.1 + 70),
        CARD_DARK,
        8,
    )
}

fn verify_opt_in_clipboard_history(e2e: &E2eSession) {
    assert!(!Privacy::default().clipboard_history);
    assert!(!e2e.session.config().get::<Privacy>().clipboard_history);

    let compositor = e2e.session.compositor();
    let copier = Copier::new(compositor);
    let paster = Paster::new(compositor);

    // Off by default: shell must not read clipboard offers and Super+V stays closed.
    copier.copy("off-by-default");
    paster.wait_pasted(&["off-by-default"]);
    compositor.move_pointer(HISTORY_POINTER.0, HISTORY_POINTER.1);
    compositor.chord(&["Super_L", "v"]);
    compositor.settle();
    assert!(
        !history_card_shown(&e2e.session),
        "clipboard history opened while disabled by default"
    );
    assert_eq!(
        copier
            .read()
            .iter()
            .filter(|entry| *entry == "off-by-default")
            .count(),
        1,
        "only Paster (not meridian-shell) should read clipboard while history is off"
    );

    // Enable opt-in clipboard history and wait for meridian-shell to reload the
    // config by opening and closing the empty history card via Super+V.
    e2e.session
        .config()
        .update(|privacy: &mut Privacy| privacy.clipboard_history = true)
        .expect("clipboard history enabled");
    wait_until("meridian-shell observes clipboard_history = true", || {
        compositor.move_pointer(HISTORY_POINTER.0, HISTORY_POINTER.1);
        compositor.chord(&["Super_L", "v"]);
        history_card_shown(&e2e.session)
    });
    compositor.key("Escape", KeyAction::Tap);
    wait_until("empty clipboard history closed", || {
        !history_card_shown(&e2e.session)
    });

    copier.copy("first-clip");
    wait_until("meridian-shell captures first-clip", || {
        copier
            .read()
            .iter()
            .filter(|entry| *entry == "first-clip")
            .count()
            >= 2
    });
    copier.copy("second-clip");
    wait_until("meridian-shell captures second-clip", || {
        copier
            .read()
            .iter()
            .filter(|entry| *entry == "second-clip")
            .count()
            >= 2
    });

    compositor.move_pointer(HISTORY_POINTER.0, HISTORY_POINTER.1);
    compositor.chord(&["Super_L", "v"]);
    wait_until("clipboard history card opened via Super+V", || {
        history_card_shown(&e2e.session)
    });
    compositor.settle();

    compositor.key("Down", KeyAction::Tap);
    compositor.key("Return", KeyAction::Tap);
    wait_until("clipboard history closed after selection", || {
        !history_card_shown(&e2e.session)
    });
    wait_until("earlier entry restored to clipboard", || {
        paster.pasted().last().map(String::as_str) == Some("first-clip")
    });
}

fn verify_global_shortcut_and_screenshot_capture(e2e: &E2eSession) {
    let compositor = e2e.session.compositor();
    let target = Window::open(compositor, "CaptureTarget");
    target.paint(GREEN);
    let target_info = compositor.wait_window("CaptureTarget");
    compositor.focus(target_info.id);
    compositor.settle();

    let shots_dir = e2e.session.directory().join("pictures/Screenshots");

    // Global shortcut Control+Print captures the whole screen without leaking Print to the window.
    compositor.chord(&["Control_L", "Print"]);
    let full_shots = wait_for_png_count(&shots_dir, 1);
    let output = &compositor.outputs()[0];
    let (width, height, pixels) = decode_png(&full_shots[0]);
    assert_eq!((width, height), (output.width, output.height));
    assert!(
        green_pixel_count(&pixels) > 10_000,
        "full-screen screenshot missing target window content"
    );
    let mode = fs::metadata(&full_shots[0])
        .expect("screenshot metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "screenshot file must be 0600");

    // Interactive Print shortcut opens the overlay, drags a region, and saves exact dimensions.
    let mid = (
        target_info.x + target_info.width / 2,
        target_info.y + target_info.height / 2,
    );
    compositor.tap("Print");
    wait_until("interactive screenshot overlay dimmed target", || {
        let [r, g, b] = compositor.screenshot().pixel(mid.0, mid.1);
        r < 20 && b < 20 && (100..200).contains(&g)
    });
    compositor.settle();
    compositor.drag((mid.0 - 60, mid.1 - 40), (mid.0 + 60, mid.1 + 40));
    compositor.tap("Return");

    let all_shots = wait_for_png_count(&shots_dir, 2);
    let region_path = all_shots
        .iter()
        .find(|path| *path != &full_shots[0])
        .expect("second PNG saved");
    let (sel_w, sel_h, sel_pixels) = decode_png(region_path);
    assert_eq!((sel_w, sel_h), (120, 80));
    assert_eq!(
        green_pixel_count(&sel_pixels),
        120 * 80,
        "selected screenshot region must be un-dimmed green"
    );
}

#[test]
fn shortcuts_clipboard_history_and_screenshot_capture() {
    let builder = Session::builder()
        .size(1280, 800)
        .dark()
        .config::<Panel>(|panel| panel.style = meridian_config::groups::EdgeStyle::Scheme);
    let mut e2e = E2eSession::start(builder, false, false);

    verify_opt_in_clipboard_history(&e2e);
    verify_global_shortcut_and_screenshot_capture(&e2e);

    e2e.check_children_alive();
}

fn pam_matrix_path() -> Option<&'static str> {
    [
        "/usr/lib64/pam_wrapper/pam_matrix.so",
        "/usr/lib/pam_wrapper/pam_matrix.so",
    ]
    .into_iter()
    .find(|path| Path::new(path).exists())
}

fn verify_osk_entry(session: &Session, keyboard_bin: &Path) {
    let compositor = session.compositor();
    compositor.fake(Fake::Touchscreen(true));
    let _keyboard: Client = session.client(session.command(keyboard_bin));

    let keyboard_layer = || -> Option<LayerInfo> {
        compositor
            .layers()
            .into_iter()
            .find(|layer| layer.namespace == "keyboard")
    };
    wait_until("meridian-keyboard layer mapped", || {
        keyboard_layer().is_some()
    });

    let field = Window::open_with_text_field(compositor, "OskTarget");
    let field_info = compositor.wait_window("OskTarget");
    compositor.focus(field_info.id);
    assert!(compositor.on_screen_keyboard(Some(Switch::On)));
    wait_until("OSK layer reaches visible height", || {
        keyboard_layer().is_some_and(|layer| layer.height >= 180)
    });
    compositor.settle();

    // Tap the letter 'a' key in the docked QWERTY grid (row 1, column 8 / 50).
    let layer = keyboard_layer().expect("keyboard layer");
    let key_left = layer.x + 8 + 6;
    let key_width = layer.width - 2 * (8 + 6);
    let key_top = layer.y + 42;
    let key_height = layer.height - 42 - 8 - 8;
    let tap_x = key_left + (8.0 / 50.0 * f64::from(key_width)) as i32;
    let tap_y = key_top + (1.5 / 4.0 * f64::from(key_height)) as i32;

    compositor.tap_touch(tap_x, tap_y);
    wait_until("OSK touch tap commits text into focused text field", || {
        !field.typed().is_empty()
    });

    assert!(!compositor.on_screen_keyboard(Some(Switch::Off)));
    compositor.settle();
}

fn verify_lock_screen_unlock(session: &Session, lock_bin: &Path, pam_matrix: &str) {
    let compositor = session.compositor();
    let user = meridian_desktop::system::account_of(rustix::process::getuid().as_raw())
        .expect("current user")
        .login;
    let services = session.directory().join("pam.d");
    fs::create_dir_all(&services).expect("pam.d directory");
    let passdb = services.join("passdb");
    fs::write(&passdb, format!("{user}:{LOCK_PASSWORD}:meridian-lock\n")).expect("passdb");
    fs::write(
        services.join("meridian-lock"),
        format!("auth required {pam_matrix} passdb={}\n", passdb.display()),
    )
    .expect("meridian-lock PAM service");

    let victim = Window::open(compositor, "BehindLock");
    compositor.wait_window("BehindLock");
    compositor.settle();
    let sample_x = compositor.outputs()[0].width / 2;
    let desktop_pixel = compositor.screenshot().pixel(sample_x, 100);

    let mut lock_cmd = session.command(lock_bin);
    lock_cmd
        .env("LD_PRELOAD", PAM_WRAPPER)
        .env("PAM_WRAPPER", "1")
        .env("PAM_WRAPPER_SERVICE_DIR", &services);
    let mut lock = session.program(lock_cmd);

    wait_until("meridian-lock covers the output", || {
        let px = compositor.screenshot().pixel(sample_x, 100);
        px != desktop_pixel && px != [0, 0, 0]
    });
    compositor.settle();

    // Wrong password keeps session locked and delivers zero keystrokes to victim.
    compositor.type_text("wrong-password");
    compositor.tap("Return");
    wait_until("lock screen reports wrong password over AT-SPI", || {
        session
            .access()
            .views("meridian-lock")
            .iter()
            .any(|view| view.name.eq_ignore_ascii_case("wrong password"))
    });
    assert!(lock.running(), "lock exited on wrong password");
    assert!(
        victim.keys().is_empty(),
        "keys leaked behind lock screen: {:?}",
        victim.keys()
    );

    compositor.type_text(LOCK_PASSWORD);
    compositor.tap("Return");
    let status = lock.wait();
    assert_eq!(
        status.code(),
        Some(0),
        "meridian-lock did not exit cleanly: {:?}",
        lock.heard()
    );
    wait_until("desktop restored after unlock", || {
        compositor.screenshot().pixel(sample_x, 100) == desktop_pixel
    });
}

#[test]
fn lock_screen_and_on_screen_keyboard_flow() {
    let keyboard_bin = workspace_bin("meridian-keyboard");
    let lock_bin = workspace_bin("meridian-lock");
    let pam_matrix = pam_matrix_path();

    let session = Session::builder()
        .size(1280, 800)
        .accessible()
        .config::<Keyboard>(|keyboard| keyboard.mode_landscape = KeysMode::Docked)
        .start();
    write_user_dirs(&session);

    if let Some(bin) = &keyboard_bin {
        verify_osk_entry(&session, bin);
    }
    if let (Some(bin), Some(matrix)) = (&lock_bin, pam_matrix) {
        verify_lock_screen_unlock(&session, bin, matrix);
    }
}
