use super::*;

const PERIOD: Duration = Duration::from_micros(16_667);
const FLIPPED: Kind = Kind::Vsync.union(Kind::HwClock).union(Kind::HwCompletion);

#[test]
fn a_frame_flipped_at_a_fixed_rate_is_told_on_its_grid_from_the_third_version() {
    assert_eq!(
        rate(Refresh::Fixed(PERIOD), FLIPPED, false, 3),
        Kind::FixedRate
    );
    assert_eq!(
        rate(Refresh::Fixed(PERIOD), FLIPPED, false, 2),
        Kind::empty()
    );
}

#[test]
fn where_the_rate_varies_only_the_surfaces_it_follows_are_told_they_set_it() {
    let variable = Refresh::Variable(PERIOD);
    assert_eq!(rate(variable, FLIPPED, true, 3), Kind::VariableRate);
    assert_eq!(rate(variable, FLIPPED, false, 3), Kind::empty());
    assert_eq!(rate(variable, FLIPPED, true, 2), Kind::empty());
}

#[test]
fn where_the_rate_varies_the_surfaces_it_follows_are_told_no_period() {
    let variable = Refresh::Variable(PERIOD);
    assert_eq!(told_period(variable, true, 3), Duration::ZERO);
    assert_eq!(told_period(variable, false, 3), PERIOD);
    assert_eq!(told_period(variable, false, 1), Duration::ZERO);
    assert_eq!(told_period(Refresh::Fixed(PERIOD), true, 3), PERIOD);
}

#[test]
fn a_frame_torn_in_or_only_foreseen_is_told_at_no_rate() {
    let torn = FLIPPED - Kind::Vsync;
    assert_eq!(rate(Refresh::Fixed(PERIOD), torn, false, 3), Kind::empty());
    assert_eq!(
        rate(Refresh::Variable(PERIOD), torn, true, 3),
        Kind::empty()
    );
    assert_eq!(
        rate(Refresh::Fixed(PERIOD), Kind::empty(), false, 3),
        Kind::empty()
    );
}
