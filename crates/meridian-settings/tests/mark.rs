//! Meridian's mark heading the About page, as the repository draws it: in a
//! binary of its own, as the compositor finds icons through the
//! environment of the process it runs in.

use meridian_testing::{Image, Session, wait_until};

const SETTINGS: &str = env!("CARGO_BIN_EXE_meridian-settings");
const MARKS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/icons/apps");

// Sample points inside the 96x96 mark's arch legs and transparent gaps at
// icon-local y = 58, inset well clear of the outer contour strokes.
const MARK_SIZE: i32 = 96;
const SAMPLE_Y: i32 = 108;
const NEAR_LEFT_DX: i32 = 18;
const GAP_DX: i32 = 32;
const NEAR_RIGHT_DX: i32 = 48;
const FAR_GAP_DX: i32 = 63;
const FAR_RIGHT_DX: i32 = 78;

const NEAR_LEG: [u8; 3] = [78, 84, 91];
const FAR_LEG: [u8; 3] = [152, 157, 162];
const LIGHT_GAP: [u8; 3] = [238, 247, 248];
const DARK_GAP: [u8; 3] = [19, 29, 30];

fn near(pixel: [u8; 3], color: [u8; 3]) -> bool {
    pixel
        .iter()
        .zip(color)
        .all(|(&channel, wanted)| channel.abs_diff(wanted) <= 6)
}

fn shows_mark_at(image: &Image, icon_left: i32, y: i32, gap: [u8; 3]) -> bool {
    near(image.pixel(icon_left + NEAR_LEFT_DX, y), NEAR_LEG)
        && near(image.pixel(icon_left + GAP_DX, y), gap)
        && near(image.pixel(icon_left + NEAR_RIGHT_DX, y), NEAR_LEG)
        && near(image.pixel(icon_left + FAR_GAP_DX, y), gap)
        && near(image.pixel(icon_left + FAR_RIGHT_DX, y), FAR_LEG)
}

fn find_mark_origin(image: &Image, window_width: i32, gap: [u8; 3]) -> Option<(i32, i32)> {
    let min_x = window_width / 4;
    let max_x = window_width
        .min(i32::try_from(image.width).unwrap_or(i32::MAX))
        .saturating_sub(MARK_SIZE);
    if min_x > max_x {
        return None;
    }
    let rows =
        std::iter::once(SAMPLE_Y).chain((SAMPLE_Y - 12..=SAMPLE_Y + 12).filter(|&y| y != SAMPLE_Y));
    for y in rows {
        let mut first = None;
        let mut last = None;
        for icon_left in min_x..=max_x {
            if shows_mark_at(image, icon_left, y, gap) {
                first.get_or_insert(icon_left);
                last = Some(icon_left);
            }
        }
        if let (Some(first), Some(last)) = (first, last)
            && last - first >= 6
        {
            return Some((i32::midpoint(first, last), y));
        }
    }
    None
}

#[test]
#[expect(unsafe_code, reason = "the marks' place is set in the environment")]
fn the_mark_is_drawn_the_same_in_the_light_style_and_the_dark() {
    let installed = std::env::temp_dir().join(format!("meridian-mark-{}", std::process::id()));
    let hicolor = installed.join("icons/hicolor");
    let apps = hicolor.join("scalable/apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        hicolor.join("index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=scalable/apps\n\n\
         [scalable/apps]\nSize=128\nMinSize=1\nMaxSize=512\nType=Scalable\n",
    )
    .unwrap();
    std::fs::copy(format!("{MARKS}/meridian.svg"), apps.join("meridian.svg")).unwrap();
    // SAFETY: the only test in its binary, before the session and every
    // thread that reads the environment start.
    unsafe {
        std::env::set_var(
            "XDG_DATA_DIRS",
            format!("{}:/usr/share", installed.display()),
        );
    }
    let session = Session::builder().size(1600, 1000).start();
    let compositor = session.compositor();
    let mut command = session.command(SETTINGS);
    command.arg("about");
    let _app = session.client(command);
    let window = compositor.wait_window("org.hexmoss.meridian.Settings").id;
    compositor.move_window(window, 0, 0);
    let mut origin = None;
    wait_until("the arches on the light page", || {
        let width = compositor.window(window).width;
        origin = find_mark_origin(&compositor.screenshot(), width, LIGHT_GAP);
        origin.is_some()
    });
    let (icon_left, sample_y) = origin.unwrap();
    (session.config())
        .update(|appearance: &mut meridian_config::groups::Appearance| {
            appearance.style = meridian_config::groups::Style::Dark;
        })
        .unwrap();
    wait_until("the same arches on the dark page", || {
        shows_mark_at(&compositor.screenshot(), icon_left, sample_y, DARK_GAP)
    });
    std::fs::remove_dir_all(&installed).unwrap();
}
