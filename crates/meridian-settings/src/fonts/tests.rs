use meridian_toolkit::{
    Context,
    surface::{Component, Surface},
    testing::Driver,
};

use super::*;

struct Empty;
impl Component for Empty {
    type Message = Shown;
    fn update(&mut self, _: Shown) {}
    fn view(&self, _: &Context) -> Vec<Surface<Shown>> {
        Vec::new()
    }
}

#[test]
fn picking_empty_titlebar_font_uses_resolved_interface_family() {
    let driver = Driver::new(|_| Empty);
    let mut page = Fonts {
        sender: driver.sender(),
        picking: None,
        families: None,
    };
    let ui = Ui::default();
    let titlebar: Field = |fonts| &mut fonts.titlebar;
    page.update(
        &ui,
        &Shown::Fonts(Message::Pick(titlebar, "Titlebars".into())),
    );
    let picking = page.picking.expect("picker opened");
    assert!(
        !picking.family.trim().is_empty(),
        "empty titlebar font must resolve to the interface font family"
    );
    assert!(
        picking.styles.iter().any(|style| style == "Bold"),
        "resolved titlebar font must preserve Bold style"
    );
    let formatted = format_choice(&picking).expect("formatted titlebar choice");
    assert!(!formatted.starts_with(' '));
    assert!(formatted.contains("Bold"));

    let empty_choice = Picking {
        family: "   ".to_owned(),
        ..picking
    };
    assert_eq!(format_choice(&empty_choice), None);
}
