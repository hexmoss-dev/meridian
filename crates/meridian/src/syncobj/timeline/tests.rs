use std::{
    fs::File,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::Arc,
};

use meridian_kms::drm::{self, control::Device as _};

use super::{Point, Syncobj};

struct Card<'a>(BorrowedFd<'a>);

impl AsFd for Card<'_> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0
    }
}

impl drm::Device for Card<'_> {}
impl drm::control::Device for Card<'_> {}

fn render_node() -> Option<Arc<OwnedFd>> {
    let node = crate::backend::gpu::test_node()?;
    let file = File::options()
        .read(true)
        .write(true)
        .open(node)
        .expect("the render node opens");
    Some(Arc::new(file.into()))
}

#[test]
fn a_sync_object_dropped_is_gone_from_the_device() {
    let Some(device) = render_node() else { return };
    let syncobj = Syncobj::create(&device).expect("a sync object");
    let handle = syncobj.handle;
    drop(syncobj);
    assert!(drm_ffi::syncobj::destroy(device.as_fd(), handle).is_err());
}

#[test]
fn a_point_signalled_after_a_fence_is_signalled_with_it() {
    let Some(device) = render_node() else { return };
    let card = Card(device.as_fd());
    let done = card.create_syncobj(true).expect("a signalled sync object");
    let fence = card.syncobj_to_fd(done, true).expect("its fence");
    let timeline = Arc::new(Syncobj::create(&device).expect("a timeline"));
    Point::new(Arc::clone(&timeline), 5)
        .signal_after(fence.as_fd())
        .expect("the fence carried over");
    let mut signalled = [0];
    drm_ffi::syncobj::query(device.as_fd(), &[timeline.handle], &mut signalled, false)
        .expect("the timeline");
    assert_eq!(signalled, [5]);
}

#[test]
fn is_signalled_reports_timeline_and_binary_point_state() {
    let Some(device) = render_node() else { return };
    let timeline = Arc::new(Syncobj::create(&device).expect("a timeline"));
    assert!(!Point::new(Arc::clone(&timeline), 5).is_signalled());
    Point::new(Arc::clone(&timeline), 5)
        .signal()
        .expect("point 5 signaled");
    assert!(Point::new(Arc::clone(&timeline), 3).is_signalled());
    assert!(Point::new(Arc::clone(&timeline), 5).is_signalled());
    assert!(!Point::new(Arc::clone(&timeline), 6).is_signalled());

    let binary = Arc::new(Syncobj::create(&device).expect("a binary syncobj"));
    assert!(!Point::new(Arc::clone(&binary), 0).is_signalled());
    drm_ffi::syncobj::signal(device.as_fd(), &[binary.handle]).expect("binary signaled");
    assert!(Point::new(binary, 0).is_signalled());
}
