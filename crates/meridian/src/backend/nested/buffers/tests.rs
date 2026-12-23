use std::io::Read;

use super::*;

#[test]
fn checked_shm_layout_rejects_zero_and_i32_overflow() {
    assert!(checked_shm_layout((0, 10)).is_err());
    assert!(checked_shm_layout((10, 0)).is_err());
    assert!(checked_shm_layout((u32::MAX, 1)).is_err());
    assert!(checked_shm_layout((65_536, 65_536)).is_err());
    assert_eq!(
        checked_shm_layout((100, 50)).expect("valid layout"),
        ShmLayout {
            width: 100,
            height: 50,
            stride: 400,
            size: 20_000,
        }
    );
}

#[test]
fn mapping_writes_subregion_directly_to_memfd() {
    let layout = checked_shm_layout((4, 3)).expect("layout");
    let file = rustix::fs::memfd_create(c"nested-shm-test", MemfdFlags::CLOEXEC).expect("memfd");
    let byte_len = layout.size.cast_unsigned() as usize;
    rustix::fs::ftruncate(&file, byte_len as u64).expect("truncate");
    let mut mapping = Mapping::new(&file, byte_len).expect("mmap");
    // 2x2 patch at (1, 1): row 0 = [A, B], row 1 = [C, D].
    let patch = [
        1, 2, 3, 4, 5, 6, 7, 8, // row 0
        9, 10, 11, 12, 13, 14, 15, 16, // row 1
    ];
    write_mapped_region(mapping.as_mut_slice(), layout, (1, 1), 2, &patch);
    drop(mapping);

    let mut backing = File::from(file);
    let mut bytes = vec![0u8; byte_len];
    backing.read_exact(&mut bytes).expect("read memfd");
    assert_eq!(&bytes[0..16], &[0; 16]);
    assert_eq!(&bytes[20..28], &patch[0..8]);
    assert_eq!(&bytes[36..44], &patch[8..16]);
}
