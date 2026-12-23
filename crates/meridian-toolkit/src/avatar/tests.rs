use std::path::Path;

use meridian_canvas::{Edit, NodeData};
use meridian_style::AVATARS;

use super::{avatar, colored, initials, initials_size};
use crate::draw::drawn_edits;

fn nodes(edits: &[Edit]) -> Vec<&NodeData> {
    edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node { node, .. } => Some(node),
            _ => None,
        })
        .collect()
}

#[test]
fn an_avatar_shows_initials_in_the_ink_of_the_colours_its_name_picks() {
    let colors = AVATARS[colored("Ada Lovelace")];
    let edits = drawn_edits::<()>(avatar("Ada Lovelace", 108.0), 300.0, 300.0);
    let nodes = nodes(&edits);
    let filled = nodes.iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle),
        _ => None,
    });
    let filled = filled.expect("its fill");
    assert_eq!((filled.rect.width, filled.rect.height), (108.0, 108.0));
    let expected_radius = (meridian_style::control_radius(108.0)
        * meridian_style::Choices::default().corner_scale)
        .min(108.0 / (2.0 * meridian_style::CONTINUOUS));
    assert_eq!(filled.radii, [expected_radius; 4]);
    assert_eq!(
        (filled.color, filled.bottom),
        (colors.top, Some(colors.bottom))
    );
    let text = nodes.iter().find_map(|node| match node {
        NodeData::Text(text) => Some(text),
        _ => None,
    });
    let text = text.expect("its initials");
    assert_eq!((text.glyphs.len(), text.color), (2, colors.ink));
    assert!(
        text.size > 20.0 && text.size <= initials_size(108.0),
        "{}",
        text.size
    );
}

#[test]
fn an_avatar_without_a_name_shows_a_figure_and_one_with_a_picture_only_that() {
    let edits = drawn_edits::<()>(avatar(" ", 64.0), 64.0, 64.0);
    assert!(
        nodes(&edits).iter().any(|node| matches!(node,
                NodeData::Icon(icon) if icon.names == ["avatar-default-symbolic"]
                    && icon.rect.width == 32.0)),
        "{edits:?}"
    );
    let edits = drawn_edits::<()>(
        avatar("Ada", 64.0).picture(Path::new("/ada.png")),
        64.0,
        64.0,
    );
    let nodes = nodes(&edits);
    assert!(nodes.iter().any(|node| matches!(node, NodeData::Image(_))));
    assert!(
        !nodes
            .iter()
            .any(|node| matches!(node, NodeData::Rectangle(_) | NodeData::Text(_)))
    );

    let bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"fake-png-bytes"[..]);
    let edits = drawn_edits::<()>(avatar("Ada", 64.0).picture_bytes(bytes), 64.0, 64.0);
    let bytes_nodes = self::nodes(&edits);
    let expected_radius = (meridian_style::control_radius(64.0)
        * meridian_style::Choices::default().corner_scale)
        .min(64.0 / (2.0 * meridian_style::CONTINUOUS));
    assert!(bytes_nodes.iter().any(|node| matches!(
        node,
        NodeData::Image(img) if img.radii == [expected_radius; 4]
    )));
    assert!(
        !bytes_nodes
            .iter()
            .any(|node| matches!(node, NodeData::Rectangle(_) | NodeData::Text(_)))
    );
}

#[test]
fn initials_are_the_first_letters_of_the_first_and_last_words_in_capitals() {
    assert_eq!(initials("ada lovelace").as_deref(), Some("AL"));
    assert_eq!(initials("  Grace Brewster Hopper ").as_deref(), Some("GH"));
    assert_eq!(initials("single").as_deref(), Some("S"));
    assert_eq!(initials("e\u{301}mile zola").as_deref(), Some("\u{c9}Z"));
    assert_eq!(initials("trailing ").as_deref(), Some("T"));
    assert_eq!(initials("   "), None);
}

#[test]
fn a_name_picks_its_colour_by_the_hash_of_its_signed_bytes() {
    // 5381 is the hash of nothing.
    assert_eq!(colored(""), 5381 % 14);
    // "a": 5381 * 33 + 97.
    assert_eq!(colored("a"), (5381 * 33 + 97) % 14);
    // A byte past ASCII counts as negative.
    assert_eq!(colored("\u{e9}"), {
        let hash = (5381u32 * 33).wrapping_sub(61) * 33 - 87;
        hash as usize % 14
    });
}

#[test]
fn initials_are_smaller_than_the_square_inside_the_circle() {
    assert!((initials_size(108.0) - (76.367 - 38.2)).abs() < 0.01);
    assert!((initials_size(10.0) - 7.071).abs() < 0.01);
}
