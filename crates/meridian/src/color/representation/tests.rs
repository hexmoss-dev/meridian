use super::*;

#[test]
fn only_what_is_advertised_is_an_encoding() {
    assert_eq!(
        encoding(
            WEnum::Value(Coefficients::Bt601),
            WEnum::Value(Range::Limited)
        ),
        Some(Encoding {
            matrix: Matrix::Bt601,
            full_range: false
        })
    );
    assert_eq!(
        encoding(
            WEnum::Value(Coefficients::Identity),
            WEnum::Value(Range::Full)
        ),
        None
    );
    assert_eq!(
        encoding(WEnum::Unknown(99), WEnum::Value(Range::Full)),
        None
    );
}
