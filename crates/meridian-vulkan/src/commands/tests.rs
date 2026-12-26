use std::{
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::Duration,
};

use super::{Commands, Device, Queue, Timeline, open_gpu_device};

fn spawn_submit(
    device: &Arc<Device>,
    queue: Queue,
    timeline: &Arc<Timeline>,
) -> (mpsc::Receiver<()>, mpsc::Receiver<()>, JoinHandle<()>) {
    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let worker_device = Arc::clone(device);
    let worker_timeline = Arc::clone(timeline);
    let worker = std::thread::spawn(move || {
        let commands =
            Commands::new(&worker_device, queue, &worker_timeline).expect("queue commands");
        commands.begin().expect("begin");
        let _ = ready_tx.send(());
        commands.submit(&[], &[]).expect("submit");
        let _ = done_tx.send(());
        commands.wait(None).expect("wait");
    });
    (ready_rx, done_rx, worker)
}

#[test]
fn submit_locks_its_own_queue_instead_of_graphics() {
    let Some(device) = open_gpu_device() else {
        return;
    };
    let video = device
        .video_encode
        .map(|encode| encode.queue)
        .filter(|queue| queue.queue != device.graphics.queue)
        .expect("a distinct non-graphics queue");
    let timeline = Timeline::new(&device).expect("a timeline");

    let graphics_guard = device.lock_queue();
    let (ready_rx, done_rx, worker) = spawn_submit(&device, video, &timeline);
    ready_rx.recv().expect("worker ready");
    let unblocked = done_rx.recv_timeout(Duration::from_millis(500)).is_ok();
    drop(graphics_guard);
    worker.join().expect("worker joined");
    assert!(
        unblocked,
        "submitting on a non-graphics queue must not block on the graphics queue lock"
    );

    let video_guard = device
        .lock_queue_for(video.queue)
        .expect("video queue lock");
    let (ready_rx, done_rx, worker) = spawn_submit(&device, video, &timeline);
    ready_rx.recv().expect("worker ready");
    let bypassed = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    drop(video_guard);
    let finished = done_rx.recv_timeout(Duration::from_secs(2)).is_ok();
    worker.join().expect("worker joined");
    assert!(
        !bypassed,
        "submitting on a non-graphics queue must serialize on that queue's lock"
    );
    assert!(
        finished,
        "submit must complete once its queue lock is released"
    );
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn submit_failure_does_not_leak_timeline_ticket() {
    let _lock = crate::device::test_lock();
    let device = super::Device::open(None, crate::Priority::Normal, true).expect("a Vulkan device");
    let timeline = Timeline::new(&device).expect("a timeline");
    let commands = Commands::new(&device, device.graphics, &timeline).expect("commands");
    assert_eq!(timeline.upcoming(), 1);

    let end_err = commands.submit_with(
        || {
            Err(crate::VulkanError::Call(
                "recording commands",
                ash::vk::Result::ERROR_OUT_OF_HOST_MEMORY,
            ))
        },
        |_| panic!("queue submit must not run when end_command_buffer fails"),
    );
    assert!(end_err.is_err());
    assert_eq!(timeline.upcoming(), 1);
    assert!(commands.ticket().is_none());

    let submit_err = commands.submit_with(
        || Ok(()),
        |ticket| {
            assert_eq!(ticket, 1);
            Err(crate::VulkanError::Call(
                "running commands",
                ash::vk::Result::ERROR_OUT_OF_HOST_MEMORY,
            ))
        },
    );
    assert!(submit_err.is_err());
    assert_eq!(timeline.upcoming(), 1);
    assert!(commands.ticket().is_none());

    let concurrent_err = commands.submit_with(
        || Ok(()),
        |ticket| {
            assert_eq!(ticket, 1);
            assert_eq!(timeline.next(), 2);
            Err(crate::VulkanError::Call(
                "running commands",
                ash::vk::Result::ERROR_OUT_OF_HOST_MEMORY,
            ))
        },
    );
    assert!(concurrent_err.is_err());
    assert_eq!(timeline.upcoming(), 3);
    assert!(commands.ticket().is_none());
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn spare_semaphores_are_capped_and_excess_are_destroyed() {
    let _lock = crate::device::test_lock();
    let device = super::Device::open(None, crate::Priority::Normal, true).expect("a Vulkan device");
    let cap = crate::device::MAX_SPARE_SEMAPHORES;
    let semaphores: Vec<_> = (0..cap + 10)
        .map(|_| super::Semaphore::new_spare(&device).expect("spare semaphore"))
        .collect();
    drop(semaphores);
    let pooled = device
        .spare_semaphores
        .lock()
        .expect("spare semaphores lock")
        .len();
    assert_eq!(pooled, cap);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn drop_timeout_leaks_timeline_and_device() {
    let _lock = crate::device::test_lock();
    let device = super::Device::open(None, crate::Priority::Normal, true).expect("a Vulkan device");
    let timeline = Timeline::new(&device).expect("a timeline");
    let commands = Commands::new(&device, device.graphics, &timeline).expect("commands");
    let weak_timeline = Arc::downgrade(&timeline);
    let weak_device = Arc::downgrade(&device);

    // Simulate an in-flight submission whose timeline ticket never signals within
    // the drop timeout while the logical device is still alive.
    commands.ticket.set(Some(999));
    drop(timeline);
    drop(device);
    drop(commands);

    assert!(
        weak_timeline.strong_count() > 0,
        "timed-out Commands::drop must keep its Timeline semaphore alive"
    );
    assert!(
        weak_device.strong_count() > 0,
        "timed-out Commands::drop must keep its logical Device alive"
    );
}
