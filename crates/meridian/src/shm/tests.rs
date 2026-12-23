use super::*;

#[test]
fn retry_intr_retries_eintr_and_propagates_other_errors() {
    let mut attempts = 0usize;
    let value = retry_intr(|| {
        attempts += 1;
        if attempts < 3 {
            Err(rustix::io::Errno::INTR)
        } else {
            Ok(42usize)
        }
    })
    .expect("should succeed after EINTR retries");
    assert_eq!((attempts, value), (3, 42));

    let mut err_attempts = 0usize;
    let err = retry_intr::<usize>(|| {
        err_attempts += 1;
        if err_attempts == 1 {
            Err(rustix::io::Errno::INTR)
        } else {
            Err(rustix::io::Errno::INVAL)
        }
    })
    .expect_err("non-EINTR error must propagate");
    assert_eq!((err_attempts, err), (2, rustix::io::Errno::INVAL));
}

#[test]
fn read_all_and_write_all_round_trip_vectored_slices() {
    let file = tempfile::tempfile().expect("tempfile");
    let a = b"hello ";
    let b = b"world!";
    let mut out = [IoSlice::new(a), IoSlice::new(b)];
    write_all(file.as_fd(), &mut out, 4).expect("write_all");

    let mut head = [0u8; 6];
    let mut tail = [0u8; 6];
    let mut input = [IoSliceMut::new(&mut head), IoSliceMut::new(&mut tail)];
    read_all(file.as_fd(), &mut input, 4).expect("read_all");
    assert_eq!(&head, b"hello ");
    assert_eq!(&tail, b"world!");
}
