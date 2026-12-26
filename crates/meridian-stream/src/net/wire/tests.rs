use super::*;

#[test]
fn a_brightness_past_either_end_is_not_read() {
    for level in [f32::NAN, -0.1, 1.5] {
        let bytes = Message::Brightness(level).to_bytes();
        assert_eq!(Message::read(&bytes), None, "{level}");
    }
}

#[test]
fn a_volume_no_control_has_is_not_read() {
    for volume in [f32::NAN, -0.5, 3.0] {
        let bytes = Message::Volume(Level {
            volume,
            muted: false,
        })
        .to_bytes();
        assert_eq!(Message::read(&bytes), None, "{volume}");
    }
}

#[test]
fn a_repair_reads_as_it_was_written_and_asks_for_so_many_at_most() {
    let repair = Repair {
        number: 41,
        indices: vec![3, 9, 200],
    };
    let mut out = Vec::new();
    repair.write(&mut out);
    assert_eq!(Repair::read(&out), Some(repair));
    let mut out = vec![REPAIR, 0, 0, 0, 0];
    out.extend_from_slice(&(Repair::MOST as u16 + 1).to_le_bytes());
    out.resize(out.len() + 2 * (Repair::MOST + 1), 0);
    assert_eq!(Repair::read(&out), None);
}

#[test]
fn a_shard_reads_as_it_was_written() {
    let header = ShardHeader {
        number: 7,
        refers_to: Some(5),
        refines: true,
        again: true,
        bytes: 1234,
        index: 3,
        originals: 4,
        recovery: 2,
        told_us: 99,
        sent_us: 100,
        after_input: 12,
    };
    let mut out = Vec::new();
    header.write(&mut out);
    assert_eq!(out.len(), ShardHeader::SIZE);
    out.extend_from_slice(b"bytes");
    assert_eq!(ShardHeader::read(&out), Some((header, &b"bytes"[..])));
}

#[test]
fn a_report_says_nothing_it_does_not_know() {
    let report = Report {
        good: None,
        lost: Some(9),
        shards_got: 10,
        shards_lost: 3,
        shards_repaired: 2,
        shards_given_up: 1,
        arrival: Some(Arrival {
            number: 8,
            first_sent_us: 1000,
            first_came_us: 3000,
            last_came_us: 4500,
            bytes: 20_000,
            shards: 13,
        }),
        ..Report::default()
    };
    let mut out = Vec::new();
    report.write(&mut out);
    assert_eq!(Report::read(&out), Some(report));
}

#[test]
fn a_message_of_any_kind_comes_back() {
    for message in [
        Message::Hello {
            version: VERSION,
            codecs: CODEC_H265,
            turn: 270,
            wanted: WantedDisplay {
                width: 2880,
                height: 1800,
                millihertz: 90_050,
                scale: 240,
            },
            quality: Quality::Faster,
        },
        Message::Fit(WantedDisplay {
            width: 1440,
            height: 900,
            millihertz: 60_000,
            scale: 120,
        }),
        Message::TryPictures,
        Message::EncodeTook(7000),
        Message::AskPassword,
        Message::AskingAtPc,
        Message::Password(Zeroizing::new(b"secret".to_vec())),
        Message::WrongPassword { left: 2 },
        Message::Accepted(Accepted {
            codec: CODEC_H265,
            width: 1800,
            height: 2880,
            rate: 90,
            turn: 270,
            qualities: true,
        }),
        Message::Quality(Quality::Sharper),
        Message::Hidden(4000),
        Message::Shown,
        Message::Bye("over".to_owned()),
        Message::Shape {
            look: 9,
            width: 24,
            height: 32,
            hotspot: (1, 2),
            last: true,
            bytes: vec![1, 2, 3],
        },
        Message::ShowShape(9),
        Message::HideShape,
        Message::PointerHeld(true),
        Message::PadAdded(PadDescription {
            pad: 3,
            name: "Pad".to_owned(),
            ids: (3, 0x45e, 0x28e, 1),
            keys: vec![304, 305],
            axes: vec![PadAxis {
                code: 0,
                value: -1,
                minimum: -32768,
                maximum: 32767,
                fuzz: 16,
                flat: 128,
                resolution: 2,
            }],
            rumble: true,
        }),
        Message::PadGone(3),
        Message::Volume(Level {
            volume: 0.25,
            muted: true,
        }),
        Message::Brightness(0.5),
    ] {
        assert_eq!(Message::read(&message.to_bytes()), Some(message));
    }
}

#[test]
fn a_debug_print_hides_the_password() {
    let said = format!(
        "{:?}",
        Message::Password(Zeroizing::new(b"secret".to_vec()))
    );
    assert!(!said.contains("secret"));
}

#[test]
fn a_cut_message_is_refused() {
    assert_eq!(Message::read(&[0, 1]), None);
    assert_eq!(Report::read(&[REPORT, 0, 1]), None);
}

#[test]
fn pad_description_bounds_name_bytes_on_write_and_read() {
    let pad = PadDescription {
        pad: 1,
        name: format!("{}{}", "a".repeat(77), "é"),
        ids: (3, 1, 2, 3),
        keys: vec![304],
        axes: Vec::new(),
        rumble: false,
    };
    let encoded = Message::PadAdded(pad).to_bytes();
    let Some(Message::PadAdded(decoded)) = Message::read(&encoded) else {
        panic!("valid pad message should decode");
    };
    assert_eq!(decoded.name, "a".repeat(77));
    assert!(decoded.name.len() <= crate::uinput_protocol::MAX_PAD_NAME);

    // Wire payload with 100 bytes and invalid trailing UTF-8 at byte 78.
    let mut raw = vec![10, 1, 78];
    raw.extend(std::iter::repeat_n(b'a', 77));
    raw.push(0xc3); // truncated UTF-8 lead byte expands to 3-byte U+FFFD
    raw.extend_from_slice(&[0u8; 8]); // ids
    raw.extend_from_slice(&0u16.to_le_bytes()); // keys len
    raw.push(0); // axes len
    raw.push(0); // rumble
    let Some(Message::PadAdded(lossy)) = Message::read(&raw) else {
        panic!("lossy pad name should decode");
    };
    assert!(
        lossy.name.len() <= crate::uinput_protocol::MAX_PAD_NAME,
        "decoded lossy name must fit in {} bytes, got {}",
        crate::uinput_protocol::MAX_PAD_NAME,
        lossy.name.len()
    );

    let mut oversized = vec![10, 1, 100];
    oversized.extend(std::iter::repeat_n(b'x', 100));
    oversized.extend_from_slice(&[0u8; 8]);
    oversized.extend_from_slice(&0u16.to_le_bytes());
    oversized.push(0);
    oversized.push(0);
    let Some(Message::PadAdded(capped)) = Message::read(&oversized) else {
        panic!("oversized pad name should decode");
    };
    assert!(
        capped.name.len() <= crate::uinput_protocol::MAX_PAD_NAME,
        "decoded oversized name must fit in {} bytes, got {}",
        crate::uinput_protocol::MAX_PAD_NAME,
        capped.name.len()
    );
}

#[test]
fn accepted_rejects_zero_and_oversized_dimensions() {
    for (width, height) in [
        (0, 1080),
        (1920, 0),
        (u32::MAX, u32::MAX),
        (16_385, 1080),
        (1920, 16_385),
    ] {
        let bytes = Message::Accepted(Accepted {
            codec: CODEC_H265,
            width,
            height,
            rate: 60,
            turn: 0,
            qualities: false,
        })
        .to_bytes();
        assert_eq!(
            Message::read(&bytes),
            None,
            "Accepted({width}x{height}) must be rejected"
        );
    }
}
