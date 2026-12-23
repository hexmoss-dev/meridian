use super::*;

#[test]
fn shared_claims_track_light_and_accelerometer_across_owner_restarts() {
    let mut claims = Claims {
        light_wanted: true,
        accelerometer_wanted: false,
        ..Claims::default()
    };
    assert_eq!(claims.light_action(), Action::None);
    assert_eq!(claims.accelerometer_action(), Action::None);

    claims.set_owned(true);
    assert_eq!(claims.light_action(), Action::Claim);
    assert_eq!(claims.accelerometer_action(), Action::None);
    claims.light_claimed = Some((Some(true), None));
    assert_eq!(claims.light_action(), Action::None);

    claims.accelerometer_wanted = true;
    assert_eq!(claims.accelerometer_action(), Action::Claim);
    claims.accelerometer_claimed = true;

    claims.light_wanted = false;
    assert_eq!(claims.light_action(), Action::Release);
    assert_eq!(claims.accelerometer_action(), Action::None);
    claims.light_claimed = None;

    // Owner restart drops active claims and reclaims only wanted sensors.
    claims.set_owned(false);
    assert!(claims.light_claimed.is_none());
    assert!(!claims.accelerometer_claimed);
    assert_eq!(claims.light_action(), Action::None);
    assert_eq!(claims.accelerometer_action(), Action::None);

    claims.set_owned(true);
    assert_eq!(claims.light_action(), Action::None);
    assert_eq!(claims.accelerometer_action(), Action::Claim);
}

#[test]
fn sensed_properties_dispatch_only_to_claimed_sensors() {
    let mut claims = Claims::default();
    let mut changed = Properties::new();
    changed.insert(
        "LightLevel".to_owned(),
        OwnedValue::try_from(zbus::zvariant::Value::from(120.0_f64)).expect("lux value"),
    );
    changed.insert(
        "AccelerometerOrientation".to_owned(),
        OwnedValue::try_from(zbus::zvariant::Value::from("left-up")).expect("orientation"),
    );

    assert_eq!(claims.update_light(&changed), None);
    assert_eq!(claims.update_orientation(&changed), None);

    claims.light_claimed = Some((Some(true), None));
    claims.accelerometer_claimed = true;
    assert_eq!(
        claims.update_light(&changed),
        Some(SensorUpdate::Light(light::LightEvent::Light(Some(120.0))))
    );
    assert_eq!(
        claims.update_orientation(&changed),
        Some(SensorUpdate::Orientation(Some(
            rotation::Orientation::LeftUp
        )))
    );
}
