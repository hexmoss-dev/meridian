use super::*;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn a_dialog_is_centred_on_its_parent() {
    let area = Some(rect(0, 0, 1000, 800));
    let at = over_parent((200, 100).into(), rect(100, 100, 400, 300), area);
    assert_eq!(at, Point::from((200, 200)));
}

#[test]
fn a_dialog_is_centred_on_what_shows_of_its_parent() {
    let area = Some(rect(0, 0, 1000, 800));
    let at = over_parent((200, 100).into(), rect(800, 100, 400, 300), area);
    assert_eq!(at, Point::from((800, 200)));
}

#[test]
fn a_dialog_stays_inside_the_area_where_it_fits() {
    let area = Some(rect(0, 32, 1000, 768));
    let at = over_parent((300, 200).into(), rect(-50, 0, 100, 100), area);
    assert_eq!(at, Point::from((0, 32)));
    let tall = over_parent((300, 900).into(), rect(100, 100, 400, 300), area);
    assert_eq!(tall.x, 150);
    assert_eq!(tall.y, 250 - 450);
}
