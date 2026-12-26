use super::*;

const KEY: Input = Input::Key {
    code: 30,
    pressed: true,
};

fn to(x: f32) -> Input {
    Input::PointerTo { x, y: 0.5 }
}

#[test]
fn every_kind_comes_back_as_it_went() {
    let all = [
        KEY,
        Input::Button {
            code: 272,
            pressed: false,
        },
        to(0.25),
        Input::PointerBy { x: -3.5, y: 2.0 },
        Input::Scroll { x: 0.0, y: -1.5 },
        Input::ScrollSteps { x: -1, y: 2 },
        Input::ScrollStop { x: true, y: false },
        Input::TouchDown {
            finger: 3,
            x: 0.1,
            y: 0.9,
        },
        Input::TouchMove {
            finger: 3,
            x: 0.2,
            y: 0.8,
        },
        Input::TouchUp { finger: 3 },
        Input::LetGo,
        Input::Pad {
            pad: 2,
            kind: 3,
            code: 1,
            value: -1000,
        },
    ];
    let mut sending = Sending::default();
    for input in all {
        sending.push(input);
    }
    let datagram = sending.datagram(7).unwrap();
    let (got, through) = Receiving::default().take(&datagram).unwrap();
    assert_eq!(got, all);
    assert_eq!(through, Some(11));
}

#[test]
fn what_was_not_heard_of_goes_again_and_arrives_once() {
    let mut sending = Sending::default();
    let mut receiving = Receiving::default();
    sending.push(KEY);
    let first = sending.datagram(0).unwrap();
    sending.push(to(0.5));
    let second = sending.datagram(0).unwrap();
    let (got, through) = receiving.take(&first).unwrap();
    assert_eq!((got.as_slice(), through), (&[KEY][..], Some(0)));
    let (got, through) = receiving.take(&second).unwrap();
    assert_eq!((got.as_slice(), through), (&[to(0.5)][..], Some(1)));
    sending.heard(1);
    assert_eq!(sending.datagram(0), None);
}

#[test]
fn a_datagram_lost_is_made_up_for_by_the_next() {
    let mut sending = Sending::default();
    let mut receiving = Receiving::default();
    sending.push(KEY);
    let _lost = sending.datagram(0).unwrap();
    sending.push(to(0.5));
    let (got, _) = receiving.take(&sending.datagram(0).unwrap()).unwrap();
    assert_eq!(got, [KEY, to(0.5)]);
}

#[test]
fn a_stale_datagram_arriving_late_changes_nothing() {
    let mut sending = Sending::default();
    let mut receiving = Receiving::default();
    sending.push(KEY);
    let stale = sending.datagram(0).unwrap();
    receiving.take(&stale).unwrap();
    sending.heard(0);
    sending.push(to(0.5));
    receiving.take(&sending.datagram(0).unwrap()).unwrap();
    let (got, through) = receiving.take(&stale).unwrap();
    assert_eq!(got, []);
    assert_eq!(through, Some(1));
}

#[test]
fn nothing_arrived_says_nothing_arrived() {
    let mut sending = Sending::default();
    sending.push(KEY);
    sending.heard(0);
    sending.push(to(0.5));
    let (got, through) = Receiving::default()
        .take(&sending.datagram(0).unwrap())
        .unwrap();
    assert!(got.is_empty(), "the one before it never came");
    assert_eq!(through, None);
}

#[test]
fn on_a_quiet_network_moves_replace_one_another_and_keys_do_not() {
    let mut sending = Sending::default();
    for _ in 0..MOVES_KEPT_UNHEARD {
        sending.push(KEY);
    }
    sending.push(to(0.1));
    sending.push(to(0.2));
    sending.push(to(0.3));
    assert_eq!(sending.unheard.len(), MOVES_KEPT_UNHEARD + 1);
    assert_eq!(
        sending.unheard.back().map(|&(input, _)| input),
        Some(to(0.3))
    );
    sending.push(KEY);
    sending.push(KEY);
    assert_eq!(sending.unheard.len(), MOVES_KEPT_UNHEARD + 3);
}

#[test]
fn a_long_wait_goes_as_much_as_fits() {
    let mut sending = Sending::default();
    for _ in 0..(MAX_IN_A_DATAGRAM + 5) {
        sending.push(KEY);
    }
    let datagram = sending.datagram(0).unwrap();
    assert!(datagram.len() + 25 <= super::super::MIN_DATAGRAM);
    assert_eq!(
        Receiving::default().take(&datagram).unwrap().0.len(),
        MAX_IN_A_DATAGRAM
    );
}

#[test]
fn a_cut_datagram_is_refused() {
    let mut sending = Sending::default();
    sending.push(KEY);
    let datagram = sending.datagram(0).unwrap();
    assert_eq!(
        Receiving::default().take(&datagram[..datagram.len() - 1]),
        None
    );
}
#[test]
fn input_sequence_wraps_past_u32_max_without_panicking() {
    let mut sending = Sending {
        first: u32::MAX,
        unheard: VecDeque::new(),
    };
    sending.push(KEY);
    sending.push(to(0.5));
    let datagram = sending.datagram(0).expect("datagram");
    let mut receiving = Receiving {
        next: u32::MAX,
        ..Receiving::default()
    };
    let (got, through) = receiving.take(&datagram).expect("take wrapping datagram");
    assert_eq!(got, [KEY, to(0.5)]);
    assert_eq!(through, Some(0));

    assert!(sending.heard(u32::MAX).is_some());
    assert!(sending.heard(0).is_some());
    assert!(!sending.has_unheard());
}
