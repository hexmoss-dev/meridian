//! Meridian's own icon theme, drawn in the session's accent.

#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

mod support;

use std::num::NonZeroU32;

use meridian_canvas::{Edit, Group, Icon, NodeData, NodeId, Rect};
use support::{Session, canvas::Painted, wait_until};

fn id(n: u32) -> NodeId {
    NodeId(NonZeroU32::new(n).unwrap())
}

fn icon_accent(accent: u32) -> [u8; 3] {
    let base = meridian_accent::icon_tones(accent).base;
    [(base >> 16) as u8, (base >> 8) as u8, base as u8]
}

fn near(one: [u8; 3], other: [u8; 3]) -> bool {
    one.iter()
        .zip(other)
        .all(|(one, other)| one.abs_diff(other) <= 16)
}

#[test]
#[expect(unsafe_code, reason = "the theme's place is set in the environment")]
fn a_folder_is_drawn_in_the_accent_and_again_when_it_changes() {
    // The theme as the repository has it, before any installed one.
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
    // SAFETY: the only test in its binary, before the session and every
    // thread that reads the environment start.
    unsafe { std::env::set_var("XDG_DATA_DIRS", format!("{data}:/usr/share")) };
    let session = Session::start();
    session.change_settings(|desktop| {
        "Meridian".clone_into(&mut desktop.look.icon_theme);
        desktop.look.accent = 0xe6_2d_42;
    });
    let mut painted = Painted::at_top_left(session.connect(), (200, 100));
    painted.edit(&[
        Edit::Size {
            width: 200,
            height: 100,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Icon(Icon {
                rect: Rect {
                    x: 20.0,
                    y: 20.0,
                    width: 64.0,
                    height: 64.0,
                },
                names: vec!["folder".to_owned()],
                palette: [[0.0, 0.0, 0.0, 1.0]; 4],
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2)],
        },
        Edit::Root(Some(id(1))),
    ]);
    // The middle of the folder's front, drawn in the accent's icon base tone.
    let front = || session.screenshot().pixel(52, 66);
    wait_until(
        || near(front(), icon_accent(0xe6_2d_42)),
        "the folder drawn in the accent",
    );
    session.change_settings(|desktop| desktop.look.accent = 0x3a_94_4a);
    wait_until(
        || near(front(), icon_accent(0x3a_94_4a)),
        "the folder drawn again in the new accent",
    );
}
