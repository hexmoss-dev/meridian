use super::*;

const REPORTS: Duration = Duration::from_millis(8);

/// A hand moving 1 px a millisecond, reported every 8 ms from `start`.
fn reported(trail: &mut Trail, start: Instant, count: u32) -> Point<f64, Logical> {
    let mut place = Point::default();
    for report in 0..count {
        place = Point::from((f64::from(report * 8), 0.0));
        trail.push(start + REPORTS * report, place);
    }
    place
}

fn spread(resampled: bool, leads: &[Duration]) -> f64 {
    let start = Instant::now();
    let frame = Duration::from_micros(11_111);
    let mut trail = Trail::default();
    let (mut reports, mut real) = (0, Point::default());
    let mut drawn = Vec::new();
    for index in 2..180 {
        let shown = start + frame * index;
        let now = start + (frame * index).saturating_sub(leads[index as usize % leads.len()]);
        while start + REPORTS * reports <= now {
            real = Point::from((f64::from(reports * 8), 0.0));
            trail.push(start + REPORTS * reports, real);
            reports += 1;
        }
        let at = if resampled {
            trail.at(now, shown, real)
        } else {
            None
        };
        drawn.push(at.unwrap_or(real).x);
    }
    let steps: Vec<f64> = drawn[90..]
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .collect();
    let most = steps.iter().copied().fold(f64::MIN, f64::max);
    let least = steps.iter().copied().fold(f64::MAX, f64::min);
    most - least
}

#[test]
fn frames_a_steady_hand_is_reported_unevenly_between_step_evenly() {
    let steady = [Duration::from_millis(4)];
    assert!(spread(false, &steady) > 7.0, "{}", spread(false, &steady));
    assert!(spread(true, &steady) < 1.0, "{}", spread(true, &steady));
}

#[test]
fn frames_starting_later_than_usual_for_their_refresh_step_evenly() {
    let long = Duration::from_millis(10);
    let leads = [long, long, long, Duration::from_micros(4_500)];
    assert!(spread(true, &leads) < 1.0, "{}", spread(true, &leads));
}

#[test]
fn the_pointer_is_foreseen_no_further_than_half_the_time_between_reports() {
    let start = Instant::now();
    let mut trail = Trail::default();
    let real = reported(&mut trail, start, 4);
    let now = start + REPORTS * 3 + Duration::from_millis(7);
    let drawn = trail.at(now, now, real);
    assert_eq!(drawn.map(|at| at.x), Some(28.0));
}

#[test]
fn a_pointer_at_rest_or_moved_elsewhere_is_drawn_where_it_is() {
    let start = Instant::now();
    let mut trail = Trail::default();
    let real = reported(&mut trail, start, 4);
    let rested = start + REPORTS * 6;
    assert_eq!(trail.at(rested, rested, real), None, "at rest");
    let now = start + REPORTS * 3;
    assert_eq!(
        trail.at(now, now, Point::from((500.0, 0.0))),
        None,
        "warped"
    );
    let mut seldom = Trail::default();
    seldom.push(start, Point::default());
    seldom.push(start + Duration::from_millis(30), Point::from((30.0, 0.0)));
    let now = start + Duration::from_millis(31);
    assert_eq!(
        seldom.at(now, now, Point::from((30.0, 0.0))),
        None,
        "too seldom"
    );
}

#[test]
fn duplicate_timestamps_overwrite_the_sample_and_stay_finite() {
    let start = Instant::now();
    let t1 = start + REPORTS;
    let t2 = start + REPORTS * 2;
    let mut trail = Trail::default();
    trail.push(start, Point::from((0.0, 0.0)));
    trail.push(t1, Point::from((8.0, 0.0)));
    trail.push(t1, Point::from((10.0, 0.0)));
    let resampled = trail
        .at(
            t1 + Duration::from_millis(1),
            t1 + Duration::from_millis(4),
            Point::from((10.0, 0.0)),
        )
        .expect("duplicate timestamp should keep resampling");
    assert!(resampled.x.is_finite() && resampled.y.is_finite());
    assert_eq!(resampled, Point::from((15.0, 0.0)));

    trail.push(t2, Point::from((20.0, 0.0)));
    let _ = trail.at(
        t2 + Duration::from_millis(1),
        t2 + Duration::from_millis(12),
        Point::from((20.0, 0.0)),
    );
    let interpolated = trail
        .at(t2 + Duration::from_millis(1), t2, Point::from((20.0, 0.0)))
        .expect("interpolated at earlier duplicate timestamp");
    assert!(interpolated.x.is_finite() && interpolated.y.is_finite());
    assert_eq!(interpolated, Point::from((10.0, 0.0)));
}
