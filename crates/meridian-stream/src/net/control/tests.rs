use super::*;

fn word(left: u8) -> Message {
    Message::WrongPassword { left }
}

#[test]
fn something_is_due_until_heard_and_again_after_a_while() {
    let (mut a, mut b) = (Control::default(), Control::default());
    let now = Instant::now();
    assert_eq!(a.due_at(now), None);
    a.send(&word(1));
    assert_eq!(a.due_at(now), Some(now));
    let sent = a.due(now).unwrap();
    assert_eq!(a.due_at(now), Some(now + AGAIN_AFTER));
    b.heard(&sent);
    assert_eq!(b.due_at(now), Some(now), "word of it is owed");
    a.heard(&b.due(now).unwrap());
    assert_eq!(a.due_at(now), None);
}

#[test]
fn messages_arrive_once_in_order_through_loss() {
    let (mut a, mut b) = (Control::default(), Control::default());
    a.send(&word(1));
    a.send(&word(2));
    let mut now = Instant::now();
    let first = a.due(now).unwrap();
    assert!(a.due(now).is_none(), "waits for an answer");
    now += AGAIN_AFTER;
    let again = a.due(now).unwrap();
    assert_eq!(first, again);
    assert_eq!(b.heard(&first), Some(word(1)));
    assert_eq!(b.heard(&again), None, "heard once");
    let answer = b.due(now).unwrap();
    assert_eq!(a.heard(&answer), None);
    let second = a.due(now).unwrap();
    assert_eq!(b.heard(&second), Some(word(2)));
    assert_eq!(a.heard(&b.due(now).unwrap()), None);
    assert!(a.is_settled());
}

#[test]
fn a_message_out_of_turn_is_not_taken() {
    let (mut a, mut b) = (Control::default(), Control::default());
    a.send(&word(1));
    a.send(&word(2));
    let now = Instant::now();
    let first = a.due(now).unwrap();
    a.heard(&{
        let mut answer = vec![wire::CONTROL];
        answer.extend_from_slice(&0_u32.to_le_bytes());
        answer.extend_from_slice(&1_u32.to_le_bytes());
        answer
    });
    let second = a.due(now).unwrap();
    assert_eq!(b.heard(&second), None);
    assert_eq!(b.heard(&first), Some(word(1)));
    assert_eq!(b.heard(&second), Some(word(2)));
}

#[test]
fn urgent_messages_do_not_wait_behind_cursor_shapes() {
    let (mut a, mut b) = (Control::default(), Control::default());
    let now = Instant::now();
    let shape = Message::Shape {
        look: 7,
        width: 32,
        height: 32,
        hotspot: (0, 0),
        last: false,
        bytes: vec![1, 2, 3],
    };
    let last_shape = Message::Shape {
        look: 7,
        width: 32,
        height: 32,
        hotspot: (0, 0),
        last: true,
        bytes: vec![4, 5, 6],
    };
    a.send(&shape);
    a.send(&last_shape);
    a.send(&Message::ShowShape(7));
    a.send(&Message::PointerHeld(true));
    a.send(&Message::Bye("done".to_owned()));

    let mut received = Vec::new();
    while !a.is_settled() {
        let pkt = a.due(now).unwrap();
        if let Some(msg) = b.heard(&pkt) {
            received.push(msg);
        }
        if let Some(ack) = b.due(now) {
            a.heard(&ack);
        }
    }
    assert_eq!(
        received,
        vec![
            Message::Bye("done".to_owned()),
            Message::PointerHeld(true),
            shape,
            last_shape,
            Message::ShowShape(7),
        ]
    );
}

fn drain_all(a: &mut Control, b: &mut Control) -> Vec<Message> {
    let now = Instant::now();
    let mut received = Vec::new();
    while !a.is_settled() {
        let pkt = a.due(now).expect("due packet");
        if let Some(msg) = b.heard(&pkt) {
            received.push(msg);
        }
        if let Some(ack) = b.due(now) {
            a.heard(&ack);
        }
    }
    received
}

#[test]
fn waiting_queue_is_bounded_and_prioritizes_bye_when_full() {
    let (mut a, mut b) = (Control::default(), Control::default());
    for i in 0..(MAX_WAITING + 20) {
        a.send(&Message::EncodeTook(u32::try_from(i).expect("fits u32")));
    }
    a.send(&Message::Bye("shutdown".to_owned()));

    let received = drain_all(&mut a, &mut b);
    assert_eq!(received.len(), MAX_WAITING);
    assert_eq!(received.first(), Some(&Message::Bye("shutdown".to_owned())));
    assert_eq!(received.get(1), Some(&Message::EncodeTook(0)));

    // Capacity is reclaimed once acknowledged.
    a.send(&Message::Shown);
    assert_eq!(drain_all(&mut a, &mut b), vec![Message::Shown]);
}

#[test]
fn waiting_queue_is_bounded_by_total_bytes() {
    let (mut a, mut b) = (Control::default(), Control::default());
    let large = Message::Password(Zeroizing::new(vec![b'x'; 2048]));
    let encoded_len = large.to_bytes().len();
    for _ in 0..MAX_WAITING {
        a.send(&large);
    }

    let received = drain_all(&mut a, &mut b);
    let expected = MAX_WAITING_BYTES / encoded_len;
    assert_eq!(received.len(), expected);
    assert!(received.len() < MAX_WAITING);
    assert!(received.len() * encoded_len <= MAX_WAITING_BYTES);
}

#[test]
fn bulk_queue_is_bounded_by_count_and_bytes() {
    let (mut a, mut b) = (Control::default(), Control::default());
    for i in 0..(MAX_BULK + 50) {
        a.send(&Message::ShowShape(u64::try_from(i).expect("fits u64")));
    }
    let received = drain_all(&mut a, &mut b);
    assert_eq!(received.len(), MAX_BULK);
    assert_eq!(received.first(), Some(&Message::ShowShape(0)));
    assert_eq!(
        received.last(),
        Some(&Message::ShowShape(
            u64::try_from(MAX_BULK - 1).expect("fits u64")
        ))
    );

    let (mut a, mut b) = (Control::default(), Control::default());
    let chunk = Message::Shape {
        look: 1,
        width: 64,
        height: 64,
        hotspot: (0, 0),
        last: false,
        bytes: vec![0xAA; 4096],
    };
    let encoded_len = chunk.to_bytes().len();
    for _ in 0..MAX_BULK {
        a.send(&chunk);
    }
    let received = drain_all(&mut a, &mut b);
    let expected = MAX_BULK_BYTES / encoded_len;
    assert_eq!(received.len(), expected);
    assert!(received.len() < MAX_BULK);
    assert!(received.len() * encoded_len <= MAX_BULK_BYTES);
}

#[test]
fn close_drops_queued_bulk_and_waiting_messages_and_delivers_bye_after_in_flight_ack() {
    let (mut a, mut b) = (Control::default(), Control::default());
    let now = Instant::now();
    a.send(&Message::PointerHeld(true));
    a.send(&Message::EncodeTook(5));
    a.send(&Message::ShowShape(9));

    // Put PointerHeld(true) in flight without acknowledging it yet.
    let in_flight = a.due(now).expect("in-flight packet");
    a.close("replaced".to_owned());

    let mut received = Vec::new();
    if let Some(msg) = b.heard(&in_flight) {
        received.push(msg);
    }
    if let Some(ack) = b.due(now) {
        a.heard(&ack);
    }
    received.extend(drain_all(&mut a, &mut b));
    assert_eq!(
        received,
        vec![
            Message::PointerHeld(true),
            Message::Bye("replaced".to_owned()),
        ]
    );
    assert!(a.is_settled());
}

#[test]
fn send_bulk_all_rejects_partial_batch_without_enqueuing_chunks() {
    let (mut a, mut b) = (Control::default(), Control::default());
    for i in 0..(MAX_BULK - 1) {
        a.send(&Message::ShowShape(u64::try_from(i).expect("fits u64")));
    }
    let batch = [
        Message::Shape {
            look: 9,
            width: 2,
            height: 2,
            hotspot: (0, 0),
            last: false,
            bytes: vec![1, 2, 3],
        },
        Message::Shape {
            look: 9,
            width: 2,
            height: 2,
            hotspot: (0, 0),
            last: true,
            bytes: vec![4, 5, 6],
        },
    ];
    assert!(!a.send_bulk_all(&batch));
    let received = drain_all(&mut a, &mut b);
    assert_eq!(received.len(), MAX_BULK - 1);
    assert!(
        received
            .iter()
            .all(|msg| !matches!(msg, Message::Shape { .. }))
    );

    assert!(a.send_bulk_all(&batch));
    assert_eq!(drain_all(&mut a, &mut b), batch);
}
