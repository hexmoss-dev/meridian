use meridian_config::groups::ControlCenter;

use crate::control_center::layout::{self, Size};

#[test]
fn the_default_ends_its_first_page_with_the_sliders() {
    let default = layout::read(ControlCenter::default().layout);
    let sizes: Vec<Size> = default.iter().map(|&(_, size)| size).collect();
    let cells = layout::pack(&sizes, 4);
    for id in ["display", "sound"] {
        let at = default
            .iter()
            .position(|(kept, _)| *kept == id)
            .expect("a slider in the default");
        assert_eq!((cells[at].page, cells[at].row), (0, 3), "{id}");
    }
}

#[test]
fn hdr_uses_slider_sizes_so_small_upgrades_to_medium() {
    let hdr = super::CONTROLS
        .iter()
        .find(|control| control.id == "hdr")
        .expect("hdr control");
    assert_eq!(hdr.sizes, [Size::Medium, Size::Wide]);
    assert_eq!(hdr.size_for(Size::Small), Size::Medium);
}

#[test]
fn profile_display_maps_known_power_modes() {
    assert_eq!(
        super::profile_display("power-saver"),
        Some((
            "power-profile-power-saver-symbolic",
            "Power Saver".to_owned()
        ))
    );
    assert_eq!(
        super::profile_display("balanced"),
        Some(("power-profile-balanced-symbolic", "Balanced".to_owned()))
    );
    assert_eq!(
        super::profile_display("performance"),
        Some((
            "power-profile-performance-symbolic",
            "Performance".to_owned()
        ))
    );
    assert_eq!(super::profile_display("unknown"), None);
}
