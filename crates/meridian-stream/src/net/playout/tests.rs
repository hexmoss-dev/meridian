use super::*;

fn counting(from: usize, frames: usize) -> Vec<f32> {
    (from..from + frames)
        .flat_map(|at| [at as f32, at as f32])
        .collect()
}

fn pulled(playout: &mut Playout, frames: usize) -> Vec<f32> {
    let mut out = vec![-1.0; frames * CHANNELS];
    playout.pull(&mut out);
    out
}

#[test]
fn nothing_plays_until_enough_is_there() {
    let mut playout = Playout::default();
    playout.push(&counting(1, START - 1));
    assert!(pulled(&mut playout, 10).iter().all(|&sample| sample == 0.0));
    playout.push(&counting(START, 1));
    assert_eq!(pulled(&mut playout, 2), [1.0, 1.0, 2.0, 2.0]);
}

#[test]
fn running_out_is_silence_and_keeps_more_from_then_on() {
    let mut playout = Playout::default();
    playout.push(&counting(1, START));
    // What it says twice as it runs low comes out too.
    pulled(&mut playout, START * 2);
    assert!(pulled(&mut playout, 3).iter().all(|&sample| sample == 0.0));
    playout.push(&counting(1, 1));
    assert_eq!(playout.wanted, START + STEP);
}

#[test]
fn sound_stopping_keeps_no_more_for_it() {
    let mut playout = Playout::default();
    playout.push(&counting(1, START));
    pulled(&mut playout, START * 2 + STARVED_FOR_LESS_THAN);
    playout.push(&counting(1, 1));
    assert_eq!(playout.wanted, START);
}

#[test]
fn sound_steady_for_long_keeps_less() {
    let mut playout = Playout::default();
    // A few more for what is kept at the start.
    for _ in 0..=STEADY_FOR / 240 + START / 240 {
        playout.push(&counting(1, 240));
        if playout.frames() >= playout.wanted {
            pulled(&mut playout, 240);
        }
    }
    assert_eq!(playout.wanted, START - STEP);
}

#[test]
fn a_faster_pc_is_evened_out_by_dropping() {
    let mut playout = Playout::default();
    playout.push(&counting(1, START * 2));
    let before = playout.frames();
    pulled(&mut playout, EVENING_EVERY * 4);
    assert!(before - playout.frames() > EVENING_EVERY * 4);
}

#[test]
fn a_slower_pc_is_evened_out_by_saying_a_frame_twice() {
    let mut playout = Playout::default();
    playout.push(&counting(1, START));
    pulled(&mut playout, 1);
    playout.samples.truncate((START - NEAR - 20) * CHANNELS);
    let before = playout.frames();
    pulled(&mut playout, EVENING_EVERY);
    assert_eq!(before - playout.frames(), EVENING_EVERY - 1);
}

#[test]
fn the_speakers_rest_a_while_after_sound_stops_and_not_before() {
    let mut playout = Playout::default();
    pulled(&mut playout, REST_AFTER - 1);
    assert!(!playout.rests());
    pulled(&mut playout, 1);
    assert!(playout.rests(), "nothing ever came");
    playout.push(&counting(1, START));
    assert!(!playout.rests());
    let played = pulled(&mut playout, START * 2);
    let ran_out = played.iter().rposition(|&sample| sample != 0.0).unwrap() / CHANNELS + 1;
    pulled(&mut playout, ran_out + REST_AFTER - START * 2 - 1);
    assert!(!playout.rests());
    pulled(&mut playout, 1);
    assert!(playout.rests(), "a second after it stopped");
}

#[test]
fn what_piled_up_in_an_outage_goes() {
    let mut playout = Playout::default();
    playout.push(&counting(1, START + TOO_FAR + 1));
    assert_eq!(playout.frames(), START);
}
