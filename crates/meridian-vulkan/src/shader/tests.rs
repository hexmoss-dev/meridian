use super::*;

#[test]
fn a_matrix_takes_a_vec4_per_column() {
    let mut block = [0u8; 48];
    put_mat3(
        &mut block,
        0,
        &[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]],
    );
    let read = |at: usize| block[at..at + 4].to_vec();
    assert_eq!(read(8), 3.0f32.to_ne_bytes());
    assert_eq!(read(16), 4.0f32.to_ne_bytes());
    assert_eq!(read(40), 9.0f32.to_ne_bytes());
    assert_eq!(read(12), [0; 4], "the padding after a column");
}
