use super::largest_icon;

#[test]
fn the_largest_icon_within_bounds_is_taken() {
    let numbers = [1, 1, 0xff00_00ff, 2, 1, 0x8000_ff00, 0xff00_0000];
    let icon = largest_icon(&numbers).expect("an icon");
    assert_eq!((icon.width, icon.height), (2, 1));
    assert_eq!(icon.pixels, [0, 0x80, 0, 0x80, 0, 0, 0, 0xff]);
}

#[test]
fn a_short_icon_is_none() {
    assert!(largest_icon(&[4, 4, 0, 0]).is_none());
}

#[test]
fn the_whole_icons_before_one_cut_short_are_taken() {
    let numbers = [2, 1, 0xff00_0000, 0xff00_0000, 4, 4, 0, 0];
    let icon = largest_icon(&numbers).expect("an icon");
    assert_eq!((icon.width, icon.height), (2, 1));
}

#[test]
fn zero_height_icon_is_ignored() {
    assert!(largest_icon(&[16, 0]).is_none());
    assert!(largest_icon(&[0, 16]).is_none());
    let numbers = [16, 0, 2, 1, 0xff00_00ff, 0xff00_ff00];
    let icon = largest_icon(&numbers).expect("a valid icon after zero-height");
    assert_eq!((icon.width, icon.height), (2, 1));
}
