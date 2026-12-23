use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};

use super::{
    CASCADE, Point, Rectangle, Size, cascade_position, centered_on, should_frame_early_on_commit,
    signal_kill,
};

#[test]
fn cascade_wraps_multi_column_and_avoids_occupied_for_up_to_20_windows() {
    let area = Rectangle::new((0, 36).into(), (1440, 804).into());
    let size = Size::from((960, 640));
    let mut occupied = Vec::new();
    let mut front = None;

    for count in 1..=20 {
        let at = cascade_position(size, area, front, &occupied)
            .unwrap_or_else(|| centered_on(size, area));
        assert!(
            at.x >= area.loc.x
                && at.y >= area.loc.y
                && at.x + size.w <= area.loc.x + area.size.w
                && at.y + size.h <= area.loc.y + area.size.h,
            "window {count} at {at:?} escaped workarea {area:?}"
        );
        assert!(
            !occupied.contains(&at),
            "window {count} collided with existing window at {at:?}"
        );
        if count == 1 {
            assert_eq!(at, centered_on(size, area));
        } else if count == 2 {
            assert_eq!(at, occupied[0] + Point::from((CASCADE, CASCADE)));
        }
        occupied.push(at);
        front = Some(at);
    }
    assert_eq!(occupied.len(), 20);
}

#[test]
fn cascade_centers_when_output_leaves_no_room_and_handles_single_axis_room() {
    let area = Rectangle::new((16, 32).into(), (600, 400).into());
    assert_eq!(
        cascade_position(
            (600, 400).into(),
            area,
            Some((16, 32).into()),
            &[(16, 32).into()]
        ),
        None
    );
    assert_eq!(
        cascade_position(
            (700, 500).into(),
            area,
            Some((16, 32).into()),
            &[(16, 32).into()]
        ),
        None
    );

    let wide = Size::from((600, 200));
    let first = centered_on(wide, area);
    let second = cascade_position(wide, area, Some(first), &[first]).expect("vertical room");
    assert_eq!(second, first + Point::from((0, CASCADE)));
    assert!(second.y + wide.h <= area.loc.y + area.size.h);

    let tall = Size::from((300, 400));
    let first = centered_on(tall, area);
    let second = cascade_position(tall, area, Some(first), &[first]).expect("horizontal room");
    assert_eq!(second, first + Point::from((CASCADE, 0)));
    assert!(second.x + tall.w <= area.loc.x + area.size.w);
}

#[test]
fn cascade_skips_preoccupied_direct_slot_and_wraps_on_small_output() {
    let area = Rectangle::new((0, 0).into(), (800, 600).into());
    let size = Size::from((600, 480));
    let mut occupied = Vec::new();
    let mut front = None;
    for count in 1..=20 {
        let at = cascade_position(size, area, front, &occupied)
            .unwrap_or_else(|| centered_on(size, area));
        assert!(
            at.x >= 0 && at.y >= 0 && at.x + size.w <= 800 && at.y + size.h <= 600,
            "small-output window {count} at {at:?} escaped {area:?}"
        );
        assert!(
            !occupied.contains(&at),
            "small-output window {count} collided at {at:?}"
        );
        occupied.push(at);
        front = Some(at);
    }

    let direct_taken = Point::from((140, 140));
    let picked = cascade_position(
        (300, 240).into(),
        area,
        Some((100, 100).into()),
        &[(100, 100).into(), direct_taken],
    )
    .expect("alternate slot");
    assert_ne!(picked, direct_taken);
    assert_ne!(picked, Point::from((100, 100)));
}

#[test]
fn fixed_refresh_fullscreen_commit_waits_for_frame_clock() {
    assert!(!should_frame_early_on_commit(false, false, false));
    assert!(!should_frame_early_on_commit(true, false, false));
    assert!(!should_frame_early_on_commit(false, true, false));
    assert!(should_frame_early_on_commit(true, true, false));
    assert!(should_frame_early_on_commit(false, false, true));
    assert!(should_frame_early_on_commit(true, false, true));
}

#[test]
fn signal_kill_terminates_child_and_skips_protected_pids() {
    let mut child = Command::new("sleep")
        .arg("60")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep");
    let pid = child.id().cast_signed();

    signal_kill(0, None);
    signal_kill(-1, None);
    signal_kill(std::process::id().cast_signed(), None);
    signal_kill(pid, Some(pid));
    assert!(
        child.try_wait().expect("try_wait").is_none(),
        "protected pid must stay alive"
    );

    signal_kill(pid, None);
    let status = child.wait().expect("wait");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}
