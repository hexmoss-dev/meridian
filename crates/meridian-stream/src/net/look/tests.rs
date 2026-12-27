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

#[test]
fn gathering_resets_orphan_bytes_when_look_id_changes() {
    let mut gathering = Gathering::default();
    let orphan_chunk = pack(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(
        gathering.take(10, (2, 2), (0, 0), false, &orphan_chunk),
        None
    );

    let next = Look {
        width: 1,
        height: 1,
        hotspot: (0, 0),
        pixels: vec![9, 8, 7, 6],
    };
    let messages = next.messages();
    let [
        Message::Shape {
            look,
            width,
            height,
            hotspot,
            last,
            bytes,
        },
    ] = messages.as_slice()
    else {
        panic!("expected single-chunk look");
    };
    assert_eq!(
        gathering.take(*look, (*width, *height), *hotspot, *last, bytes),
        Some((*look, next))
    );
}

#[test]
fn unpack_rejects_trailing_remainder_bytes() {
    let mut packed = pack(&[1, 2, 3, 4]);
    packed.push(0xFF);
    assert_eq!(unpack(&packed, PIXEL), None);
}

#[test]
fn zero_dimensions_interleaved_ids_and_trailing_bytes_are_rejected() {
    let mut gathering = Gathering::default();
    assert_eq!(gathering.take(1, (0, 0), (0, 0), true, &[]), None);
    assert_eq!(gathering.take(1, (2, 0), (0, 0), true, &[]), None);
    assert_eq!(gathering.take(1, (0, 2), (0, 0), true, &[]), None);

    // Trailing leftover bytes past 6-byte run records must be rejected.
    assert_eq!(unpack(&[1, 0, 1, 2, 3, 4, 0xaa], 4), None);

    // A partial transmission from look 1 followed by a complete look 2 must
    // reset instead of concatenating mismatched fragments.
    let look_two = Look {
        width: 1,
        height: 1,
        hotspot: (0, 0),
        pixels: vec![10, 20, 30, 40],
    };
    let packed_two = pack(&look_two.pixels);
    assert_eq!(
        gathering.take(111, (2, 2), (0, 0), false, &[1, 0, 9, 9, 9, 9]),
        None
    );
    assert_eq!(
        gathering.take(
            look_two.id(),
            (look_two.width, look_two.height),
            look_two.hotspot,
            true,
            &packed_two,
        ),
        Some((look_two.id(), look_two))
    );
}
