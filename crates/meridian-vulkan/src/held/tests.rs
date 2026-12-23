use super::*;

#[test]
fn a_texture_counts_until_it_goes() {
    let held = Arc::new(Held::default());
    let first = held.count("pictures", 100);
    let second = held.count("pictures", 50);
    let glyphs = held.count("glyphs", 400);
    assert_eq!(
        held.holdings(),
        [
            Holding {
                what: "glyphs",
                textures: 1,
                bytes: 400
            },
            Holding {
                what: "pictures",
                textures: 2,
                bytes: 150
            },
        ]
    );
    drop((first, glyphs));
    assert_eq!(
        held.holdings(),
        [Holding {
            what: "pictures",
            textures: 1,
            bytes: 50
        }]
    );
    drop(second);
    assert_eq!(held.holdings(), []);
}
