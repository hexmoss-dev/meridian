use super::*;

pub(crate) fn qwerty() -> Keys {
    let mut keys = Keys::new(1.0);
    for (row, (letters, shift)) in [("qwertyuiop", 0.0), ("asdfghjkl", 0.5), ("zxcvbnm", 1.5)]
        .into_iter()
        .enumerate()
    {
        for (column, letter) in letters.chars().enumerate() {
            keys.place(letter, (column as f32 + shift, row as f32));
        }
    }
    keys
}

pub(crate) const LISTED: &str = "the\t5000000\nto\t3000000\nyou\t2900000\n\
    for\t900000\nhello\t300000\nhelp\t280000\nhell\t90000\nworld\t200000\n\
    word\t150000\nwould\t600000\nquick\t40000\nquiet\t30000\ntie\t25000\n\
    type\t20000\ntyping\t9000\ngood\t400000\ngod\t120000\nfour\t110000\n\
    fir\t2000\ncafé\t15000\nkeyboard\t8000\ngoing\t350000\ngoal\t50000\n";

#[test]
fn a_beginning_goes_on_to_the_commonest_words_first() {
    let lexicon = Lexicon::parse(LISTED);
    assert_eq!(lexicon.complete("hel", 3), ["hello", "help", "hell"]);
    assert_eq!(lexicon.complete("Hel", 1), ["Hello"]);
    assert_eq!(lexicon.complete("caf", 1), ["café"]);
    assert_eq!(lexicon.complete("zz", 3), [""; 0]);
}

#[test]
fn the_user_s_words_are_known_until_taken_out() {
    let mut lexicon = Lexicon::parse(LISTED);
    assert!(!lexicon.knows("Meridian"));
    lexicon.add("Meridian");
    assert!(lexicon.knows("meridian"));
    assert_eq!(lexicon.complete("meri", 1), ["Meridian"]);
    assert_eq!(lexicon.own().collect::<Vec<_>>(), ["Meridian"]);
    lexicon.remove("Meridian");
    assert!(!lexicon.knows("Meridian"));
}

#[test]
fn a_layout_s_language_is_its_own_or_its_layout_s() {
    let registry = "<layout><configItem><name>ua</name>\
        <description>Ukrainian</description><languageList><iso639Id>ukr</iso639Id>\
        </languageList></configItem><variantList><variant><configItem>\
        <name>phonetic</name><description>Ukrainian (phonetic)</description>\
        </configItem></variant><variant><configItem><name>crh</name>\
        <description>Crimean Tatar (Turkish Q)</description><languageList>\
        <iso639Id>crh</iso639Id></languageList></configItem></variant>\
        </variantList></layout>";
    assert_eq!(language(registry, "Ukrainian").as_deref(), Some("ukr"));
    assert_eq!(
        language(registry, "Ukrainian (phonetic)").as_deref(),
        Some("ukr")
    );
    assert_eq!(
        language(registry, "Crimean Tatar (Turkish Q)").as_deref(),
        Some("crh")
    );
    assert_eq!(language(registry, "Klingon"), None);
}

#[test]
fn words_keep_the_case_they_were_typed_in() {
    assert_eq!(cased_as("Teh", "the"), "The");
    assert_eq!(cased_as("TEH", "the"), "THE");
    assert_eq!(cased_as("teh", "the"), "the");
}
