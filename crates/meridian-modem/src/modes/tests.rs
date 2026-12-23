use super::*;

const G2: u32 = 1 << 1;
const G3: u32 = 1 << 2;
const G4: u32 = 1 << 3;
const G5: u32 = 1 << 4;

#[test]
fn each_generation_is_offered_with_the_older_ones_it_can_fall_back_to() {
    let supported = [
        (G4, 0),
        (G2, 0),
        (G2 | G3, G2),
        (G2 | G3, G3),
        (G2 | G3 | G4, 0),
        (G3 | G4, G4),
        (G2 | G3 | G4 | G5, 0),
        (G4 | G5, G5),
    ];
    assert_eq!(
        up_to(&supported),
        [
            Modes::from_raw((G2 | G3 | G4 | G5, 0)),
            Modes::from_raw((G2 | G3 | G4, 0)),
            Modes::from_raw((G2 | G3, G3)),
            Modes::from_raw((G2, 0)),
        ]
    );
}

#[test]
fn a_modem_that_may_only_use_any_generation_is_offered_none() {
    assert_eq!(up_to(&[(ANY, 0)]), []);
    assert_eq!(Modes::from_raw((ANY, 0)).newest(), None);
}

#[test]
fn modes_are_named_by_their_newest_generation() {
    let newest = |allowed| Modes::from_raw((allowed, 0)).newest();
    assert_eq!(newest(G4 | G5), Some(Generation::Fifth));
    assert_eq!(newest(G2 | G3 | G4), Some(Generation::Fourth));
    assert_eq!(newest(G3), Some(Generation::Third));
    assert_eq!(newest(1), Some(Generation::Second));
    assert_eq!(newest(0), None);
}
