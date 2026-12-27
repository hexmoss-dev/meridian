use super::*;

fn encode(recovery: &mut Recovery, order: u32) -> (u32, Option<u32>, Plan) {
    let plan = recovery.plan(true);
    let (number, refers_to) = recovery.encoded(&plan, order);
    (number, refers_to, plan)
}

fn lost_after(last_good: u32, number: u32) -> Report {
    Report {
        good: Some(last_good),
        lost: Some(number),
        ..Report::default()
    }
}

fn lost(number: u32) -> Report {
    Report {
        lost: Some(number),
        ..Report::default()
    }
}

fn good(number: u32) -> Report {
    Report {
        good: Some(number),
        ..Report::default()
    }
}

#[test]
fn starting_over_goes_on_counting_with_a_picture_on_its_own() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    encode(&mut recovery, 1);
    recovery.start_over();
    let (number, refers_to, plan) = encode(&mut recovery, 0);
    assert_eq!((number, refers_to, plan.from), (2, None, None));
}

#[test]
fn the_first_picture_stands_alone_and_the_next_follows_it() {
    let mut recovery = Recovery::default();
    let (number, refers_to, plan) = encode(&mut recovery, 0);
    assert_eq!((number, refers_to, plan.from), (0, None, None));
    let (number, refers_to, plan) = encode(&mut recovery, 1);
    assert_eq!((number, refers_to, plan.from), (1, Some(0), Some(0)));
}

#[test]
fn a_loss_goes_around_to_what_the_client_has() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    assert!(!recovery.report(&good(0)));
    encode(&mut recovery, 1);
    encode(&mut recovery, 2);
    assert!(recovery.report(&lost_after(0, 2)));
    assert!(recovery.needs_a_picture());
    let (number, refers_to, plan) = encode(&mut recovery, 3);
    assert_eq!((number, refers_to), (3, Some(0)));
    assert_eq!(plan.keep, [0]);
    assert!(!recovery.needs_a_picture());
}

#[test]
fn a_loss_with_nothing_known_to_be_there_starts_over() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    encode(&mut recovery, 1);
    assert!(recovery.report(&lost(1)));
    let (_, refers_to, plan) = encode(&mut recovery, 0);
    assert_eq!((refers_to, plan.from), (None, None));
}

#[test]
fn reports_of_a_loss_dealt_with_are_not_acted_on_again() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    recovery.report(&good(0));
    encode(&mut recovery, 1);
    assert!(recovery.report(&lost_after(0, 1)));
    encode(&mut recovery, 2);
    assert!(!recovery.report(&lost_after(0, 1)), "said before it heard");
    assert!(
        recovery.report(&lost_after(0, 2)),
        "what went around was lost too"
    );
}

#[test]
fn what_the_client_has_moves_forward_as_it_says_so() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    recovery.report(&good(0));
    encode(&mut recovery, 1);
    encode(&mut recovery, 2);
    let plan = recovery.plan(true);
    assert_eq!(plan.keep, [2, 0, 1]);
    recovery.report(&good(2));
    let plan = recovery.plan(true);
    assert_eq!(
        plan.keep,
        [2, 1],
        "the candidate took the place of what was safe"
    );
}

#[test]
fn what_is_too_far_back_is_not_gone_back_to() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    recovery.report(&good(0));
    for order in 1..=MAX_PICTURES_BACK {
        encode(&mut recovery, order);
    }
    recovery.report(&lost_after(0, MAX_PICTURES_BACK));
    assert_eq!(recovery.plan(true).from, None);
}

#[test]
fn report_with_no_good_and_active_loss_clears_safe_for_idr() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    recovery.report(&good(0));
    encode(&mut recovery, 1);
    encode(&mut recovery, 2);

    // Client cleared its good set (e.g. decoder reset) and asks for an IDR.
    assert!(recovery.report(&Report {
        good: None,
        lost: Some(2),
        ..Report::default()
    }));
    assert_eq!(
        recovery.plan(true),
        Plan {
            from: None,
            keep: Vec::new()
        }
    );
}

#[test]
fn plan_without_long_term_refs_requests_idr_on_loss() {
    let mut recovery = Recovery::default();
    encode(&mut recovery, 0);
    recovery.report(&good(0));
    encode(&mut recovery, 1);
    assert!(recovery.report(&lost_after(0, 1)));
    assert_eq!(recovery.plan(true).from, Some(0));
    assert_eq!(
        recovery.plan(false),
        Plan {
            from: None,
            keep: Vec::new()
        }
    );
}
