use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use super::*;

#[test]
fn a_picture_is_read_premultiplied_in_the_order_shared_memory_takes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("half.png");
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 3, 2);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&[0xFF, 0x80, 0x00, 0x80].repeat(6)))
        .unwrap();
    let pixels = zbus::block_on(decode(&path, None, None)).unwrap();
    assert_eq!((pixels.width, pixels.height), (3, 2));
    let pixel = &pixels.bytes[..4];
    let expected: [u8; 4] = if cfg!(target_endian = "little") {
        [0x00, 0x40, 0x80, 0x80]
    } else {
        [0x80, 0x80, 0x40, 0x00]
    };
    for (channel, expected) in pixel.iter().zip(expected) {
        assert!(channel.abs_diff(expected) <= 1, "{pixel:02x?}");
    }
}

#[test]
fn a_picture_is_decoded_within_its_limit_and_from_files_alone() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("wide.png");
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 200, 100);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&[0xFF; 4].repeat(200 * 100)))
        .unwrap();
    let pixels = zbus::block_on(decode(&path, Some(32), None)).unwrap();
    assert_eq!((pixels.width, pixels.height, pixels.stride), (32, 16, 128));
    let pipe = directory.path().join("pipe.png");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &pipe,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    assert!(matches!(
        zbus::block_on(decode(&pipe, Some(32), None)),
        Err(meridian_picture::LoadError::NotFile)
    ));
}

#[test]
fn picture_bytes_decodes_in_memory_without_disk_file_and_enforces_limit() {
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, 40, 20);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&[0xFF, 0x00, 0x80, 0xFF].repeat(800)))
            .unwrap();
    }
    let pixels = zbus::block_on(decode_bytes(Arc::from(png_bytes), Some(20), None)).unwrap();
    assert_eq!((pixels.width, pixels.height, pixels.stride), (20, 10, 80));

    // Corrupt bytes return an error without panicking.
    assert!(zbus::block_on(decode_bytes(Arc::from(&b"not an image"[..]), None, None)).is_err());

    // Oversized input is rejected before invoking the loader.
    let oversized: Arc<[u8]> = vec![0_u8; 64 * 1024 * 1024 + 1].into();
    assert!(matches!(
        zbus::block_on(decode_bytes(oversized, None, None)),
        Err(meridian_picture::LoadError::Refused(_))
    ));
}

fn test_pictures() -> (meridian_loop::Loop, Connection, Pictures) {
    use wayland_client::Proxy;

    let event_loop = meridian_loop::Loop::new().expect("event loop");
    let (client, _server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let connection = Connection::from_socket(client).expect("wayland connection");
    let weak = connection.backend().downgrade();
    let canvases = Canvases::Compositor(
        crate::protocol::meridian_canvas_manager_v1::MeridianCanvasManagerV1::inert(weak.clone()),
    );
    let shm = Some(WlShm::inert(weak));
    let queue = connection.new_event_queue::<Heard>();
    let pictures = Pictures::new(canvases, (shm, None), queue.handle(), Weak::new());
    (event_loop, connection, pictures)
}

fn insert_read_vector(
    pictures: &mut Pictures,
    connection: &Connection,
    bytes: &Arc<[u8]>,
    side: u32,
    memory: usize,
) -> BytesKey {
    use wayland_client::Proxy;

    let key = pictures.bytes_key(bytes);
    let id = pictures.next_handle().expect("image handle");
    let object = Handed::Compositor(MeridianCanvasImageV1::inert(
        connection.backend().downgrade(),
    ));
    pictures.bytes.entries.insert(
        key,
        CacheEntry {
            shown: 1,
            drawing: true,
            side: Some(side),
            again: None,
            state: DecodeState::Read {
                id,
                size: (side, side),
                memory,
                object,
            },
            extra: (),
        },
    );
    key
}

#[test]
fn let_go_bytes_releases_again_slot_and_prunes_queue() {
    let (_event_loop, connection, mut pictures) = test_pictures();
    for index in 0..5_u8 {
        let bytes: Arc<[u8]> = Arc::from([index; 8]);
        let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1024);
        let _ = pictures.request_bytes(&bytes, (128.0, 128.0), false);
        assert!(
            pictures.bytes.entries[&key].again.is_some(),
            "vector re-decode {index} should start immediately"
        );
        pictures.let_go_bytes(key);
        assert_eq!(
            pictures.bytes.in_flight, 0,
            "canceling in-flight re-decode {index} must release its slot"
        );
    }

    let mut active_keys = Vec::new();
    for index in 10..14_u8 {
        let bytes: Arc<[u8]> = Arc::from([index; 8]);
        let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1024);
        let _ = pictures.request_bytes(&bytes, (128.0, 128.0), false);
        active_keys.push(key);
    }
    assert_eq!(pictures.bytes.in_flight, MAX_IN_FLIGHT_BYTES_PICTURES);

    let queued_bytes: Arc<[u8]> = Arc::from([20_u8; 8]);
    let queued_key = insert_read_vector(&mut pictures, &connection, &queued_bytes, 32, 1024);
    let _ = pictures.request_bytes(&queued_bytes, (128.0, 128.0), false);
    assert!(pictures.bytes.queue.iter().any(|(q, ..)| *q == queued_key));
    pictures.let_go_bytes(queued_key);
    assert!(
        !pictures.bytes.queue.iter().any(|(q, ..)| *q == queued_key),
        "hiding an entry must prune its queued re-decode"
    );

    let waiting_bytes: Arc<[u8]> = Arc::from([21_u8; 8]);
    let waiting_key = insert_read_vector(&mut pictures, &connection, &waiting_bytes, 32, 1024);
    let _ = pictures.request_bytes(&waiting_bytes, (128.0, 128.0), false);
    pictures.let_go_bytes(active_keys[0]);
    assert!(
        pictures.bytes.entries[&waiting_key].again.is_some(),
        "releasing an active re-decode slot must pump queued work"
    );
}

#[test]
fn request_bytes_deduplicates_queue_and_pump_decrements_replaced_again() {
    let (_event_loop, connection, mut pictures) = test_pictures();
    pictures.bytes.in_flight = MAX_IN_FLIGHT_BYTES_PICTURES;
    let bytes: Arc<[u8]> = Arc::from([30_u8; 8]);
    let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1024);

    let _ = pictures.request_bytes(&bytes, (128.0, 128.0), false);
    let _ = pictures.request_bytes(&bytes, (256.0, 256.0), false);
    assert_eq!(
        pictures.bytes.queue.len(),
        1,
        "repeated re-decode requests must deduplicate bytes queue"
    );
    assert_eq!(pictures.bytes.queue[0].1.1, Some(256));

    pictures.bytes.queue.clear();
    pictures
        .bytes
        .entries
        .get_mut(&key)
        .expect("kept entry")
        .again = Some(meridian_loop::Task::start(async {}));
    pictures.bytes.in_flight = 1;
    pictures
        .bytes
        .queue
        .push_back((key, (Arc::clone(&bytes), Some(512)), true));
    pictures.pump_bytes_queue();
    assert_eq!(
        pictures.bytes.in_flight, 1,
        "replacing an existing again task must not leak a decoder slot"
    );
}

#[test]
fn finish_bytes_decode_adjusts_lru_memory_for_unshown_entry() {
    let (_event_loop, connection, mut pictures) = test_pictures();
    let bytes: Arc<[u8]> = Arc::from([40_u8; 8]);
    let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1000);
    pictures.let_go_bytes(key);
    assert_eq!(pictures.bytes.lru_memory, 1000);

    pictures.finish_bytes_decode(
        key,
        Ok(Pixels {
            width: 20,
            height: 50,
            stride: 80,
            bytes: vec![0_u8; 4000],
            drawing: true,
        }),
        true,
    );
    let current_memory = match pictures.bytes.entries.get(&key).map(|kept| &kept.state) {
        Some(DecodeState::Read { memory, .. }) => *memory,
        _ => unreachable!("cached read entry"),
    };
    assert_eq!(
        pictures.bytes.lru_memory, current_memory,
        "bytes lru_memory must stay synchronized with cached Read entry memory"
    );

    pictures.shown_bytes(&HashSet::new(), &HashSet::from([key]));
    assert_eq!(
        pictures.bytes.lru_memory, 0,
        "reclaiming the entry from LRU must subtract its full current memory"
    );
}

pub(super) fn insert_read_picture(
    pictures: &mut Pictures,
    connection: &Connection,
    path: &Path,
    size: (u32, u32),
    memory: usize,
    drawing: bool,
) -> PathId {
    use wayland_client::Proxy;

    let id = pictures.intern_retain(path);
    let image_id = pictures.next_handle().expect("image handle");
    let object = Handed::Compositor(MeridianCanvasImageV1::inert(
        connection.backend().downgrade(),
    ));
    pictures.pictures.entries.insert(
        id,
        CacheEntry {
            shown: 0,
            drawing,
            side: Some(size.0.max(size.1)),
            again: None,
            state: DecodeState::Read {
                id: image_id,
                size,
                memory,
                object,
            },
            extra: FileExtra::default(),
        },
    );
    id
}

#[test]
fn shown_steady_frames_preserve_counts_and_apply_generation_bumps() {
    use crate::draw::Pictures as _;

    let (_event_loop, connection, mut pictures) = test_pictures();
    let path_a = Path::new("/tmp/steady_a.png");
    let path_b = Path::new("/tmp/steady_b.png");
    let id_a = insert_read_picture(&mut pictures, &connection, path_a, (64, 64), 4096, false);
    let id_b = insert_read_picture(&mut pictures, &connection, path_b, (64, 64), 4096, false);

    let mut shown = Shown::default();
    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
        assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
        assert!(asking.shown.paths_changed);
        asking.commit();
    }
    assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
    assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 1);
    assert_eq!(pictures.pictures.entries[&id_b].shown, 1);
    assert_eq!(pictures.pictures.entries[&id_b].extra.drawn, 1);

    // Steady frames with the same paths skip diffing and reuse scratch map capacity.
    let mut steady_capacity = 0;
    for frame in 0..5 {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
        assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
        assert!(!asking.shown.paths_changed);
        asking.commit();
        if frame == 0 {
            steady_capacity = shown.asked_paths.capacity();
            assert!(steady_capacity >= 2);
        } else {
            assert_eq!(shown.asked_paths.capacity(), steady_capacity);
        }
    }
    assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
    assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 1);

    // Reloading path_a advances its generation and parks the previous object in `earlier`.
    let replacement = {
        use wayland_client::Proxy;
        let image_id = pictures.next_handle().expect("replacement handle");
        let object = Handed::Compositor(MeridianCanvasImageV1::inert(
            connection.backend().downgrade(),
        ));
        DecodeState::Read {
            id: image_id,
            size: (128, 128),
            memory: 16384,
            object,
        }
    };
    pictures.apply_decoded(id_a, replacement, false, true);
    assert_eq!(pictures.pictures.entries[&id_a].extra.generation, 1);
    assert_eq!(pictures.pictures.entries[&id_a].extra.earlier.len(), 1);
    assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 0);

    // Drawing the next frame detects the generation change and retires the earlier object.
    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
        assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
        assert!(asking.shown.paths_changed);
        asking.commit();
    }
    assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
    assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 1);
    assert!(pictures.pictures.entries[&id_a].extra.earlier.is_empty());
}

#[test]
fn shown_retention_eviction_and_uninterning_stay_in_sync() {
    use crate::draw::Pictures as _;

    let (_event_loop, connection, mut pictures) = test_pictures();
    let path_a = Path::new("/tmp/evict_a.png");
    let path_b = Path::new("/tmp/evict_b.png");
    let half_cap = MAX_CACHED_PICTURES_MEMORY / 2 + 1024;
    let id_a = insert_read_picture(
        &mut pictures,
        &connection,
        path_a,
        (64, 64),
        half_cap,
        false,
    );
    let id_b = insert_read_picture(
        &mut pictures,
        &connection,
        path_b,
        (64, 64),
        half_cap,
        false,
    );

    let mut shown = Shown::default();
    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
        asking.commit();
    }
    assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
    assert!(pictures.pictures.lru.is_empty());

    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
        asking.commit();
    }
    assert_eq!(pictures.pictures.entries[&id_a].shown, 0);
    assert_eq!(pictures.pictures.entries[&id_b].shown, 1);
    assert_eq!(pictures.pictures.lru_memory, half_cap);

    {
        let mut asking = shown.begin(&mut pictures);
        asking.commit();
    }
    assert!(!pictures.pictures.entries.contains_key(&id_a));
    assert!(!pictures.path_to_id.contains_key(path_a));
    assert!(!pictures.id_to_path.contains_key(&id_a));
    assert!(pictures.pictures.entries.contains_key(&id_b));
    assert_eq!(pictures.pictures.lru_memory, half_cap);

    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
        asking.commit();
    }
    assert_eq!(pictures.pictures.entries[&id_b].shown, 1);
    assert_eq!(pictures.pictures.lru_memory, 0);
    assert!(pictures.pictures.lru.is_empty());
}

#[test]
fn shown_multi_size_picture_and_thumbnails_share_one_path_id() {
    use crate::draw::Pictures as _;

    let (_event_loop, connection, mut pictures) = test_pictures();
    let path = Path::new("/tmp/multi_size.svg");
    let id = insert_read_picture(&mut pictures, &connection, path, (32, 32), 2048, true);

    let mut shown = Shown::default();
    // Same path drawn at two sizes triggers a larger re-decode while tracking one PathId.
    // Two thumbnail sizes share that same PathId without duplicating path storage.
    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path, (32.0, 32.0), false).is_some());
        assert!(asking.picture(path, (128.0, 128.0), false).is_some());
        let _ = asking.thumbnail(path, 64);
        let _ = asking.thumbnail(path, 128);
        asking.commit();
    }
    assert_eq!(shown.paths.len(), 1);
    assert_eq!(shown.thumbnails.len(), 2);
    assert_eq!(pictures.pictures.entries[&id].side, Some(128));
    assert!(pictures.pictures.entries[&id].again.is_some());
    assert_eq!(pictures.path_to_id.len(), 1);
    assert_eq!(pictures.id_to_path[&id].1, 3);

    // Steady frame with the same two thumbnails skips thumbnail diffing.
    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path, (32.0, 32.0), false).is_some());
        let _ = asking.thumbnail(path, 64);
        let _ = asking.thumbnail(path, 128);
        assert!(!asking.shown.paths_changed);
        assert!(!asking.shown.thumbnails_changed);
        asking.commit();
    }

    // Drop one thumbnail size; the PathId stays interned for the remaining thumbnail and picture.
    {
        let mut asking = shown.begin(&mut pictures);
        assert!(asking.picture(path, (32.0, 32.0), false).is_some());
        let _ = asking.thumbnail(path, 64);
        asking.commit();
    }
    assert_eq!(shown.thumbnails.len(), 1);
    assert_eq!(pictures.id_to_path[&id].1, 2);
}

#[test]
fn shm_buffer_rejects_empty_narrow_stride_and_short_pixels() {
    use wayland_client::Proxy;

    let (_event_loop, connection, mut pictures) = test_pictures();
    pictures.shm = Some(WlShm::inert(connection.backend().downgrade()));

    assert!(pictures.shm_buffer("empty-w", 0, 4, 16, &[0; 64]).is_err());
    assert!(pictures.shm_buffer("empty-h", 4, 0, 16, &[0; 64]).is_err());
    assert!(
        pictures
            .shm_buffer("bad-stride", 4, 4, 12, &[0; 64])
            .is_err()
    );
    assert!(
        pictures
            .shm_buffer("short-buf", 4, 4, 16, &[0; 32])
            .is_err()
    );
}

#[test]
fn picture_cache_resets_side_when_hiding_during_upscale() {
    let (_event_loop, connection, mut pictures) = test_pictures();
    let path = Path::new("/tmp/upscale_cancel.svg");
    let id = insert_read_picture(&mut pictures, &connection, path, (32, 32), 1024, true);
    pictures.pictures.entries.get_mut(&id).expect("entry").shown = 1;

    let _ = pictures.request_picture(path, (128.0, 128.0), false);
    assert_eq!(pictures.pictures.entries[&id].side, Some(128));
    assert!(pictures.pictures.entries[&id].again.is_some());

    pictures.let_go(id);
    assert_eq!(
        pictures.pictures.entries[&id].side, None,
        "canceling an in-flight upscale must clear requested side so reshown entry retries"
    );
    assert_eq!(pictures.pictures.in_flight, 0);

    // Reshowing at 128px triggers a fresh upscale decode.
    pictures.pictures.claim_from_lru(&id);
    pictures.pictures.entries.get_mut(&id).expect("entry").shown = 1;
    let _ = pictures.request_picture(path, (128.0, 128.0), false);
    assert_eq!(pictures.pictures.entries[&id].side, Some(128));
    assert!(pictures.pictures.entries[&id].again.is_some());
}

#[test]
fn small_request_concurrency_and_batch_bounds_are_enforced() {
    assert_eq!(MAX_IN_FLIGHT_PICTURES, 8);
    assert_eq!(MAX_IN_FLIGHT_THUMBNAILS, 8);
    assert!(is_small_request(Some(256), None));
    assert!(is_small_request(None, Some(512)));
    assert!(!is_small_request(None, None));
    assert!(!is_small_request(Some(1024), Some(1024)));

    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.png");
    std::fs::write(&empty, []).unwrap();
    assert!(read_small_regular_file(&empty).unwrap().is_none());

    let pipe = dir.path().join("fifo.png");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &pipe,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    assert!(matches!(
        read_small_regular_file(&pipe),
        Err(meridian_picture::LoadError::NotFile)
    ));
}

fn write_mock_loader(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join(name);
    std::fs::write(&path, body).expect("write mock loader");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .expect("chmod mock loader");
    path
}

const MOCK_CRASHABLE_LOADER: &str = r#"#!/bin/sh
echo "$$" >> "$(dirname "$0")/pids.log"
ready=0
for arg in "$@"; do
    [ "$arg" = "--ready" ] && ready=1
done
[ "$ready" = 1 ] && printf 'MBL1'
while true; do
    hdr=$(dd bs=1 count=12 2>/dev/null | wc -c)
    [ "$hdr" -eq 0 ] && exit 0
    [ "$hdr" -eq 12 ] || exit 1
    body=$(dd bs=1 count=5 2>/dev/null)
    [ "$body" = "GOOD!" ] || exit 1
    printf '\000\000\000\000\001\000\000\000\001\000\000\000\000\000\000\000\004\000\000\000\012\024\036\377'
done
"#;

#[test]
fn batch_pool_survives_worker_crash_without_disabling_pool() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loader = write_mock_loader(dir.path(), "mock-loader", MOCK_CRASHABLE_LOADER);
    let poison = dir.path().join("poison.img");
    let good = dir.path().join("good.img");
    std::fs::write(&poison, b"CRASH").expect("write poison");
    std::fs::write(&good, b"GOOD!").expect("write good");

    let pool = BatchPool::new(loader, SMALL_WORKER_IDLE_TTL);

    // Even a crash on the very first job must not permanently disable the pool.
    assert!(matches!(
        pool.decode_file(&poison, Some(64), None),
        BatchOutcome::Fallback
    ));
    assert!(
        !pool.unsupported.load(Ordering::Relaxed),
        "worker crash on a poison image must not mark batch mode unsupported"
    );
    assert!(matches!(
        pool.decode_file(&good, Some(64), None),
        BatchOutcome::Decoded(Pixels {
            width: 1,
            height: 1,
            ..
        })
    ));

    // A warm idle worker crashing on a poison image + retry worker crashing must still leave the pool usable.
    assert!(matches!(
        pool.decode_file(&poison, Some(64), None),
        BatchOutcome::Fallback
    ));
    assert!(!pool.unsupported.load(Ordering::Relaxed));
    assert!(matches!(
        pool.decode_file(&good, Some(64), None),
        BatchOutcome::Decoded(Pixels {
            width: 1,
            height: 1,
            ..
        })
    ));

    // A worker killed by a signal before completing the handshake is a transient failure,
    // not a permanent unsupported-loader condition.
    let sigkill_loader = write_mock_loader(dir.path(), "sigkill-loader", "#!/bin/sh\nkill -9 $$\n");
    let transient_pool = BatchPool::new(sigkill_loader, SMALL_WORKER_IDLE_TTL);
    assert!(matches!(
        transient_pool.decode_file(&good, Some(64), None),
        BatchOutcome::Fallback
    ));
    assert!(
        !transient_pool.unsupported.load(Ordering::Relaxed),
        "signal kill before handshake must not mark batch mode unsupported"
    );
}

#[test]
fn batch_pool_reaps_idle_workers_without_subsequent_decode() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loader = write_mock_loader(dir.path(), "mock-loader", MOCK_CRASHABLE_LOADER);
    let good = dir.path().join("good.img");
    std::fs::write(&good, b"GOOD!").expect("write good");

    let pool = BatchPool::new(loader, Duration::from_millis(80));
    assert!(matches!(
        pool.decode_file(&good, Some(64), None),
        BatchOutcome::Decoded(Pixels {
            width: 1,
            height: 1,
            ..
        })
    ));
    assert_eq!(pool.idle_count(), 1);
    let pid: u32 = std::fs::read_to_string(dir.path().join("pids.log"))
        .expect("pids.log")
        .trim()
        .parse()
        .expect("worker pid");

    let deadline = Instant::now() + Duration::from_secs(2);
    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    while (pool.idle_count() > 0 || proc_dir.exists()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        pool.idle_count(),
        0,
        "idle batch worker must be removed after idle TTL without another decode"
    );
    assert!(
        !proc_dir.exists(),
        "expired idle worker process {pid} must exit and be reaped (no zombie)"
    );
}

#[test]
fn batch_pool_marks_unsupported_on_legacy_loader_without_retrying() {
    for exit_code in [1, 2] {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = format!(
            "#!/bin/sh\necho \"$$\" >> \"$(dirname \"$0\")/pids.log\"\necho \"unknown argument $1\" >&2\nexit {exit_code}\n"
        );
        let loader = write_mock_loader(dir.path(), "legacy-loader", &script);
        let good = dir.path().join("good.img");
        std::fs::write(&good, b"GOOD!").expect("write good");

        let pool = BatchPool::new(loader, SMALL_WORKER_IDLE_TTL);
        assert!(matches!(
            pool.decode_file(&good, Some(64), None),
            BatchOutcome::Fallback
        ));
        assert!(
            pool.unsupported.load(Ordering::Relaxed),
            "legacy loader exiting {exit_code} without handshake must mark batch unsupported"
        );
        assert!(matches!(
            pool.decode_file(&good, Some(64), None),
            BatchOutcome::Fallback
        ));
        let spawns = std::fs::read_to_string(dir.path().join("pids.log"))
            .expect("pids.log")
            .lines()
            .count();
        assert_eq!(
            spawns, 1,
            "unsupported batch pool must not respawn loader on subsequent calls"
        );
    }
}

const MOCK_STALLING_LOADER: &str = r#"#!/bin/sh
echo "$$" >> "$(dirname "$0")/pids.log"
printf 'MBL1'
while true; do
    hdr=$(dd bs=1 count=12 2>/dev/null | wc -c)
    [ "$hdr" -eq 0 ] && exit 0
    [ "$hdr" -eq 12 ] || exit 1
    body=$(dd bs=1 count=5 2>/dev/null)
    if [ "$body" = "GOOD!" ]; then
        printf '\000\000\000\000\001\000\000\000\001\000\000\000\000\000\000\000\004\000\000\000\012\024\036\377'
    elif [ "$body" = "TRICK" ]; then
        printf '\000\000\000\000\001\000\000\000'
        exec sleep 4
    else
        exec sleep 4
    fi
done
"#;

fn assert_all_logged_pids_reaped(pid_log: &Path, expected_count: usize) {
    let pids: Vec<u32> = std::fs::read_to_string(pid_log)
        .expect("read pids.log")
        .lines()
        .map(|line| line.trim().parse().expect("parse worker pid"))
        .collect();
    assert_eq!(pids.len(), expected_count, "unexpected worker spawn count");
    for pid in pids {
        let proc_dir = PathBuf::from(format!("/proc/{pid}"));
        let state = std::fs::read_to_string(proc_dir.join("status"))
            .ok()
            .and_then(|text| {
                text.lines()
                    .find(|line| line.starts_with("State:"))
                    .map(str::to_owned)
            });
        assert!(
            !proc_dir.exists(),
            "stalled batch worker {pid} was not killed and reaped (status: {state:?})"
        );
    }
}

#[test]
fn batch_pool_times_out_stalled_worker_and_reaps_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loader = write_mock_loader(dir.path(), "stall-loader", MOCK_STALLING_LOADER);
    let pid_log = dir.path().join("pids.log");
    let good = dir.path().join("good.img");
    let stall = dir.path().join("stall.img");
    let partial = dir.path().join("partial.img");
    std::fs::write(&good, b"GOOD!").expect("write good");
    std::fs::write(&stall, b"STALL").expect("write stall");
    std::fs::write(&partial, b"TRICK").expect("write partial");

    let pool = BatchPool::new(loader, SMALL_WORKER_IDLE_TTL)
        .with_exchange_timeout(Duration::from_millis(80));

    for (index, input) in [&stall, &partial].into_iter().enumerate() {
        let started = Instant::now();
        assert!(matches!(
            pool.decode_file(input, Some(64), None),
            BatchOutcome::Fallback
        ));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "stalled batch exchange must time out promptly"
        );
        assert_eq!(pool.idle_count(), 0);
        assert!(!pool.unsupported.load(Ordering::Relaxed));
        assert_all_logged_pids_reaped(&pid_log, index + 1);
    }

    // Warm worker succeeds, then stalls on the next job; it must be reaped without retrying.
    assert!(matches!(
        pool.decode_file(&good, Some(64), None),
        BatchOutcome::Decoded(Pixels {
            width: 1,
            height: 1,
            ..
        })
    ));
    assert_eq!(pool.idle_count(), 1);

    let started = Instant::now();
    assert!(matches!(
        pool.decode_file(&stall, Some(64), None),
        BatchOutcome::Fallback
    ));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(pool.idle_count(), 0);
    assert_all_logged_pids_reaped(&pid_log, 3);

    assert!(matches!(
        pool.decode_file(&good, Some(64), None),
        BatchOutcome::Decoded(Pixels {
            width: 1,
            height: 1,
            ..
        })
    ));
}

#[test]
fn batch_pool_times_out_stalled_handshake_and_reaps_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loader = write_mock_loader(
        dir.path(),
        "handshake-stall",
        "#!/bin/sh\necho \"$$\" >> \"$(dirname \"$0\")/pids.log\"\nexec sleep 4\n",
    );
    let good = dir.path().join("good.img");
    std::fs::write(&good, b"GOOD!").expect("write good");

    let pool = BatchPool::new(loader, SMALL_WORKER_IDLE_TTL)
        .with_exchange_timeout(Duration::from_millis(80));
    let started = Instant::now();
    assert!(matches!(
        pool.decode_file(&good, Some(64), None),
        BatchOutcome::Fallback
    ));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stalled batch handshake must time out promptly"
    );
    assert!(!pool.unsupported.load(Ordering::Relaxed));
    assert_all_logged_pids_reaped(&dir.path().join("pids.log"), 1);
}
