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
