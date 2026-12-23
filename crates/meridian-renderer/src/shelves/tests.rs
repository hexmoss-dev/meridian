use super::*;

#[test]
fn pictures_near_a_shelf_height_share_it_and_others_start_their_own() {
    let mut shelves = Shelves::new((1024, 1024).into());
    assert_eq!(shelves.allocate((10, 14).into()), Some((0, 0).into()));
    assert_eq!(shelves.allocate((10, 16).into()), Some((10, 0).into()));
    // Too short for the shelf: it would waste more than a third.
    assert_eq!(shelves.allocate((10, 8).into()), Some((0, 16).into()));
    assert_eq!(shelves.allocate((10, 30).into()), Some((0, 24).into()));
    assert_eq!(shelves.allocate((1024, 10).into()), Some((0, 56).into()));
    assert_eq!(shelves.allocate((10, 1024).into()), None);
    assert_eq!(shelves.bottom(), 68);
}
