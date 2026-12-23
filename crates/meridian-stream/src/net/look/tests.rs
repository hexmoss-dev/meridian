use super::*;

#[test]
fn a_look_too_large_is_not_made_room_for() {
    let mut gathering = Gathering::default();
    let run = [0xff, 0xff, 1, 2, 3, 4];
    assert_eq!(
        gathering.take(1, (u16::MAX, u16::MAX), (0, 0), true, &run),
        None
    );
    assert_eq!(gathering.take(1, (1, 1), (0, 0), false, &[0; 1200]), None);
    assert_eq!(gathering.bytes, [] as [u8; 0]);
}

fn gather(messages: Vec<Message>) -> Option<(u64, Look)> {
    let mut gathering = Gathering::default();
    let mut whole = None;
    for message in messages {
        let Message::Shape {
            look,
            width,
            height,
            hotspot,
            last,
            bytes,
        } = message
        else {
            panic!("not a part of a look");
        };
        whole = gathering.take(look, (width, height), hotspot, last, &bytes);
    }
    whole
}

#[test]
fn a_look_arrives_as_it_was_across_its_parts() {
    let mut pixels = vec![0; 96 * 96 * PIXEL];
    for (at, byte) in pixels.iter_mut().enumerate().skip(9000) {
        *byte = (at * at % 251) as u8;
    }
    let look = Look {
        width: 96,
        height: 96,
        hotspot: (3, 4),
        pixels,
    };
    let messages = look.messages();
    assert!(messages.len() > 1);
    assert_eq!(gather(messages), Some((look.id(), look)));
}

#[test]
fn nothing_much_packs_small() {
    let look = Look {
        width: 96,
        height: 96,
        hotspot: (0, 0),
        pixels: vec![0; 96 * 96 * PIXEL],
    };
    assert_eq!(look.messages().len(), 1);
    assert_eq!(gather(look.messages()), Some((look.id(), look)));
}

#[test]
fn a_look_that_does_not_come_to_its_size_is_refused() {
    assert_eq!(unpack(&pack(&[1, 2, 3, 4]), 8), None);
    assert_eq!(unpack(&pack(&[1; 16]), 8), None);
}

#[test]
fn looks_are_told_apart_by_their_hotspot_too() {
    let one = Look {
        width: 1,
        height: 1,
        hotspot: (0, 0),
        pixels: vec![1; 4],
    };
    let other = Look {
        hotspot: (1, 0),
        ..one.clone()
    };
    assert_ne!(one.id(), other.id());
}
