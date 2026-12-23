use super::*;

fn tablet() -> Panel {
    Panel {
        name: "DSI-1".to_owned(),
        width: 2880,
        height: 1800,
        scale: 240,
        millihertz: 90_050,
        turn: Transform::_270,
    }
}

#[test]
fn a_part_of_the_panel_keeps_the_layout_as_the_scale_follows() {
    let half = tablet().wanted((1, 2), 90_050);
    assert_eq!((half.width, half.height, half.scale), (1440, 900, 120));
    let most = tablet().wanted((3, 4), 90_050);
    assert_eq!((most.width, most.height, most.scale), (2160, 1348, 180));
}

#[test]
fn sizes_are_multiples_of_four() {
    let panel = Panel {
        width: 1921,
        height: 1081,
        ..tablet()
    };
    let whole = panel.wanted((1, 1), 60_000);
    assert_eq!((whole.width % 4, whole.height % 4), (0, 0));
}
