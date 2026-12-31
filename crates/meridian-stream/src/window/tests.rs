use std::os::fd::OwnedFd;

use meridian_media::{
    decode::{DecodeBuffers, ShmBuffer},
    gpu::{ColorEncoding, Planes},
};
use rustix::fs::{MemfdFlags, memfd_create};

use super::buffers::{BufferFingerprint, needs_buffer_reset};

const NV12: u32 = u32::from_le_bytes(*b"NV12");

fn make_dmabuf_slot(width: u32, height: u32, modifier: u64) -> Planes {
    let fd: OwnedFd = memfd_create("window-sync-dmabuf", MemfdFlags::CLOEXEC).expect("memfd");
    let fd2 = fd.try_clone().expect("clone memfd");
    Planes {
        fourcc: NV12,
        modifier,
        width,
        height,
        planes: vec![(fd, 0, width), (fd2, width * height, width)],
        encoding: ColorEncoding::default(),
    }
}

fn make_shm_slot(width: u32, height: u32) -> ShmBuffer {
    let fd: OwnedFd = memfd_create("window-sync-shm", MemfdFlags::CLOEXEC).expect("memfd");
    ShmBuffer {
        fd,
        width,
        height,
        stride: width * 4,
    }
}

#[test]
fn needs_buffer_reset_detects_same_length_pool_switch_and_allows_lazy_growth() {
    let slot0_a = make_dmabuf_slot(128, 64, 0);
    let slot1_a = make_dmabuf_slot(128, 64, 0);

    let pool_len1 = [slot0_a];
    let existing: Vec<BufferFingerprint> =
        BufferFingerprint::list(DecodeBuffers::Dmabuf(&pool_len1))
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .expect("fingerprints");

    // Identical 1 -> 1 pool does not reset.
    let same = BufferFingerprint::list(DecodeBuffers::Dmabuf(&pool_len1));
    assert!(!needs_buffer_reset(&existing, &same));

    // Lazy growth (1 -> 2) with unchanged slot 0 keeps existing registration.
    let [slot0_a] = pool_len1;
    let grown_pool = [slot0_a, slot1_a];
    let grown = BufferFingerprint::list(DecodeBuffers::Dmabuf(&grown_pool));
    assert!(!needs_buffer_reset(&existing, &grown));

    // Same-length (1 -> 1) pool switch with a distinct dmabuf inode triggers reset.
    let slot0_b = make_dmabuf_slot(128, 64, 0);
    let replaced_pool = [slot0_b];
    let replaced = BufferFingerprint::list(DecodeBuffers::Dmabuf(&replaced_pool));
    assert!(
        needs_buffer_reset(&existing, &replaced),
        "same-length 1 -> 1 pool switch must force forget_buffers()"
    );

    // Same-length (1 -> 1) metadata change (modifier) triggers reset even on same fd.
    let [mut slot0_mod, slot1_keep] = grown_pool;
    slot0_mod.modifier = 1;
    let mod_pool = [slot0_mod];
    let mod_changed = BufferFingerprint::list(DecodeBuffers::Dmabuf(&mod_pool));
    assert!(needs_buffer_reset(&existing, &mod_changed));

    // Shrinking pool (2 -> 1) triggers reset.
    let existing_two: Vec<BufferFingerprint> = grown
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .expect("two fingerprints");
    let shrunk = BufferFingerprint::list(DecodeBuffers::Dmabuf(&[slot1_keep]));
    assert!(needs_buffer_reset(&existing_two, &shrunk));
}

#[test]
fn needs_buffer_reset_detects_same_length_shm_pool_switch() {
    let shm_a = [make_shm_slot(64, 48)];
    let existing: Vec<BufferFingerprint> = BufferFingerprint::list(DecodeBuffers::Shm(&shm_a))
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .expect("shm fingerprints");

    assert!(!needs_buffer_reset(
        &existing,
        &BufferFingerprint::list(DecodeBuffers::Shm(&shm_a))
    ));

    let shm_b = [make_shm_slot(64, 48)];
    assert!(
        needs_buffer_reset(
            &existing,
            &BufferFingerprint::list(DecodeBuffers::Shm(&shm_b))
        ),
        "same-length SHM pool switch must trigger reset"
    );
}
