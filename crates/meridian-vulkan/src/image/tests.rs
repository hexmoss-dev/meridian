use super::*;

struct Kept(usize);

impl Spare for Kept {
    fn bytes(&self) -> usize {
        self.0
    }
}

#[test]
fn a_flush_covers_the_atoms_written_and_runs_to_the_end_past_the_buffer() {
    assert_eq!(atoms(300..700, 4096), Some((256, 512)));
    assert_eq!(atoms(0..1, 4096), Some((0, 256)));
    assert_eq!(atoms(512..768, 4096), Some((512, 256)));
    assert_eq!(atoms(3900..4000, 4000), Some((3840, vk::WHOLE_SIZE)));
    assert_eq!(atoms(3900..4000, 4096), Some((3840, vk::WHOLE_SIZE)));
}

#[test]
fn ycbcr_linear_requires_sampled_image_filter_linear() {
    let chroma_only = vk::FormatFeatureFlags2::MIDPOINT_CHROMA_SAMPLES
        | vk::FormatFeatureFlags2::SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER;
    let ycbcr = Ycbcr::of(
        vk::Format::G8_B8R8_2PLANE_420_UNORM,
        Encoding::default(),
        chroma_only,
    )
    .expect("midpoint chroma supported");
    assert!(
        !ycbcr.linear,
        "linear sampler filtering must require SAMPLED_IMAGE_FILTER_LINEAR"
    );

    let both = chroma_only | vk::FormatFeatureFlags2::SAMPLED_IMAGE_FILTER_LINEAR;
    let ycbcr = Ycbcr::of(
        vk::Format::G8_B8R8_2PLANE_420_UNORM,
        Encoding::default(),
        both,
    )
    .expect("both filter flags supported");
    assert!(ycbcr.linear);
}

#[test]
fn spares_are_let_go_of_a_while_after_they_were_kept() {
    let spares = Spares::default();
    assert_eq!(spares.until(), None);
    let before = Instant::now();
    spares.keep(Kept(10));
    let until = spares.until().expect("one kept");
    assert!(until >= before + SPARE_FOR);
    spares.let_go(until.checked_sub(Duration::from_millis(1)).unwrap());
    assert!(spares.take(|_| true).is_some());
    spares.keep(Kept(10));
    spares.let_go(until + SPARE_FOR);
    assert_eq!(spares.until(), None);
}

#[test]
fn the_smallest_spare_that_fits_is_taken_and_all_go_when_memory_runs_short() {
    let spares = Spares::default();
    for bytes in [30, 10, 20, 10] {
        spares.keep(Kept(bytes));
    }
    let taken = spares.take(|kept| kept.0 >= 15).expect("one fits");
    assert_eq!(taken.0, 20);
    assert!(spares.take(|kept| kept.0 > 30).is_none());
    spares.let_go_of_all();
    assert_eq!(spares.until(), None);
}

#[test]
fn spares_evict_oldest_entries_first_past_the_byte_cap() {
    let spares = Spares::default();
    spares.keep(Kept(30 << 20));
    spares.keep(Kept(20 << 20));
    spares.keep(Kept(10 << 20));
    spares.keep(Kept(20 << 20));
    assert_eq!(spares.bytes(), 50 << 20);
    assert!(spares.has_pending_free());
    assert!(spares.take(|kept| kept.0 == (30 << 20)).is_none());
    assert_eq!(
        spares
            .take(|kept| kept.0 == (10 << 20))
            .expect("10 MiB kept")
            .0,
        10 << 20
    );
    assert_eq!(spares.bytes(), 40 << 20);
    assert!(spares.free_one(Instant::now()));
    assert!(!spares.has_pending_free());
}

#[test]
fn spares_defer_evicted_drops_and_pace_one_per_free_one() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Tracked(usize, Arc<AtomicUsize>);
    impl Spare for Tracked {
        fn bytes(&self) -> usize {
            self.0
        }
    }
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.1.fetch_add(1, Ordering::Relaxed);
        }
    }

    let dropped = Arc::new(AtomicUsize::new(0));
    let spares = Spares::default();
    for _ in 0..4 {
        spares.keep(Tracked(30 << 20, Arc::clone(&dropped)));
    }
    // 2 kept (60 MiB <= 64 MiB cap), 2 evicted into pending_free without dropping yet.
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    assert!(spares.has_pending_free());

    assert!(spares.free_one(Instant::now()));
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
    assert!(spares.has_pending_free());

    assert!(spares.free_one(Instant::now()));
    assert_eq!(dropped.load(Ordering::Relaxed), 2);
    assert!(!spares.has_pending_free());
}

#[test]
fn a_frame_frees_one_dmabuf_let_go_of_and_the_rest_past_the_most_waiting() {
    assert_eq!(freed_now(0), 0);
    assert_eq!(freed_now(1), 1);
    assert_eq!(freed_now(MAX_RELEASED), 1);
    assert_eq!(freed_now(MAX_RELEASED + 3), 3);
}

fn fd_pair() -> (std::os::unix::net::UnixStream, OwnedFd) {
    let (reader, writer) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    reader
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    (reader, OwnedFd::from(writer))
}

fn assert_fd_open(reader: &mut std::os::unix::net::UnixStream) {
    use std::io::Read;
    reader.set_nonblocking(true).expect("nonblocking");
    let mut buf = [0u8; 1];
    let err = reader.read(&mut buf).expect_err("fd must still be open");
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
}

fn assert_fd_closed(reader: &mut std::os::unix::net::UnixStream) {
    use std::io::Read;
    reader.set_nonblocking(false).expect("blocking");
    let mut buf = [0u8; 1];
    assert_eq!(reader.read(&mut buf).expect("read eof"), 0);
}

#[test]
fn active_flush_paces_released_dmabufs_until_next_run_completes() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, crate::Priority::Normal, true).expect("a Vulkan device");
    let timeline = Timeline::new(&device).expect("a timeline");
    let commands =
        crate::commands::Commands::new(&device, device.graphics, &timeline).expect("commands");
    let released = Arc::new(Released::default());

    let mut readers = Vec::new();
    for _ in 0..MAX_RELEASED + 2 {
        let (reader, fd) = fd_pair();
        readers.push(reader);
        drop(test_released_placeholder(&device, &released, fd));
    }

    commands.begin().expect("begin 1");
    commands.submit(&[], &[]).expect("submit 1");
    commands.wait(None).expect("wait 1");

    released.free(&timeline);
    assert_eq!(
        released.waiting.lock().expect("waiting").len(),
        MAX_RELEASED
    );
    assert_eq!(released.open.lock().expect("open").len(), 2);
    assert_fd_open(&mut readers[0]);
    assert_fd_open(&mut readers[1]);

    released.free(&timeline);
    assert_eq!(
        released.waiting.lock().expect("waiting").len(),
        MAX_RELEASED - 1
    );
    assert_eq!(released.open.lock().expect("open").len(), 3);
    assert_fd_open(&mut readers[0]);

    commands.begin().expect("begin 2");
    commands.submit(&[], &[]).expect("submit 2");
    commands.wait(None).expect("wait 2");

    released.free(&timeline);
    for reader in &mut readers[..3] {
        assert_fd_closed(reader);
    }
    assert_fd_open(&mut readers[3]);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn idle_flush_drains_waiting_and_open_once_last_run_completes() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, crate::Priority::Normal, true).expect("a Vulkan device");
    let timeline = Timeline::new(&device).expect("a timeline");
    let commands =
        crate::commands::Commands::new(&device, device.graphics, &timeline).expect("commands");
    let released = Arc::new(Released::default());

    let mut readers = Vec::new();
    for _ in 0..3 {
        let (reader, fd) = fd_pair();
        readers.push(reader);
        drop(test_released_placeholder(&device, &released, fd));
    }

    commands.begin().expect("begin 1");
    commands.submit(&[], &[]).expect("submit 1");
    // Active flush moves one entry to `open` gated on upcoming ticket 2.
    released.free(&timeline);
    assert!(released.has_pending());
    assert_eq!(released.waiting.lock().expect("waiting").len(), 2);
    assert_eq!(released.open.lock().expect("open").len(), 1);

    // Before ticket 1 is known reached, idle flush must not drain prematurely.
    released.free_idle(&timeline);
    assert!(released.has_pending());
    assert_eq!(released.waiting.lock().expect("waiting").len(), 2);
    assert_eq!(released.open.lock().expect("open").len(), 1);
    assert_fd_open(&mut readers[0]);

    // Once ticket 1 completes, idle flush drains everything with no ticket 2.
    commands.wait(None).expect("wait 1");
    released.free_idle(&timeline);
    assert!(!released.has_pending());
    for reader in &mut readers {
        assert_fd_closed(reader);
    }
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn mapped_rejects_zero_size_and_atoms_clamps_out_of_bounds_ranges() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, crate::Priority::Normal, true).expect("a Vulkan device");
    let zero = Mapped::new(&device, 0, vk::BufferUsageFlags::TRANSFER_SRC, Host::Writes);
    assert!(
        matches!(zero, Err(VulkanError::Misuse(_))),
        "Mapped::new with size=0 must fail with Misuse, got {:?}",
        zero.err()
    );
    assert_eq!(device.validation_errors(), 0);

    // Offset past buffer size must clamp to an empty no-op flush.
    assert_eq!(atoms(4096..5000, 4096), None);
    // Range ending near usize::MAX must not overflow next_multiple_of.
    assert_eq!(atoms(0..usize::MAX, usize::MAX), Some((0, vk::WHOLE_SIZE)));
}
