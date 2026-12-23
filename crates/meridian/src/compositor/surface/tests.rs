use super::*;

#[test]
fn offsets_not_yet_taken_add_up_and_regions_follow_the_newest() {
    let mut current = SurfaceAttributes {
        buffer_delta: Some((3, 4).into()),
        ..SurfaceAttributes::default()
    };
    SurfaceAttributes {
        buffer_delta: Some((1, -1).into()),
        buffer_scale: 2,
        input_region: Some(RegionAttributes::default()),
        ..SurfaceAttributes::default()
    }
    .merge_into(&mut current);
    assert_eq!(current.buffer_delta, Some((4, 3).into()));
    assert_eq!(current.buffer_scale, 2);
    assert_eq!(current.input_region, Some(RegionAttributes::default()));
    SurfaceAttributes::default().merge_into(&mut current);
    assert_eq!(current.buffer_delta, Some((4, 3).into()));
    assert_eq!(current.input_region, None);
}

#[test]
fn damage_gathered_without_a_buffer_stays_bounded() {
    let mut pending = SurfaceAttributes::default();
    let mut current = SurfaceAttributes::default();
    for at in 0..10_000 {
        pending.add_damage(Damage::Buffer(Rectangle::new(
            (at, 0).into(),
            (1, 1).into(),
        )));
        pending.commit().merge_into(&mut current);
        assert!(current.damage.len() <= MAX_DAMAGE, "{at}");
    }
    for _ in 0..10_000 {
        pending.add_damage(Damage::Surface(Rectangle::new(
            (0, 0).into(),
            (1, 1).into(),
        )));
    }
    assert!(pending.damage.len() <= MAX_DAMAGE);
}
