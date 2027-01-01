use std::time::Duration;

use super::{
    LoadError, MAX_DECODED_BYTES, Picture, frames_taken, pixel_bytes, read_picture_with_limit,
};

fn read_picture(bytes: &[u8]) -> Result<Picture, LoadError> {
    read_picture_with_limit(bytes, MAX_DECODED_BYTES).expect("in-memory read")
}

#[test]
fn frames_the_loader_wrote_are_read_with_their_delays() {
    let written: Vec<u8> = [1_u32, 1, 0, 2, 3, 3, 40]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .chain([1, 2, 3, 4])
        .chain(70_u32.to_le_bytes())
        .chain([5, 6, 7, 8])
        .collect();
    let read = frames_taken(&written).expect("two frames");
    assert_eq!(read.own, (3, 3));
    let frames = read.frames;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].1, Duration::from_millis(40));
    assert_eq!(frames[1].0.pixels, [5, 6, 7, 8]);
    assert_eq!(frames[1].1, Duration::from_millis(70));
    let cut: Vec<u8> = [1_u32, 1, 0, 2, 3, 3, 40]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .chain([1, 2, 3, 4])
        .collect();
    assert!(matches!(frames_taken(&cut), Err(LoadError::Short { .. })));
}

#[test]
fn what_the_loader_wrote_is_read_as_its_size_and_pixels() {
    let written: Vec<u8> = [
        2_u32.to_le_bytes(),
        1_u32.to_le_bytes(),
        1_u32.to_le_bytes(),
    ]
    .concat()
    .into_iter()
    .chain([1, 2, 3, 4, 5, 6, 7, 8])
    .collect();
    assert_eq!(
        read_picture(&written).expect("a picture"),
        Picture {
            width: 2,
            height: 1,
            pixels: vec![1, 2, 3, 4, 5, 6, 7, 8],
            drawing: true,
        }
    );
    let short = [
        2_u32.to_le_bytes(),
        1_u32.to_le_bytes(),
        0_u32.to_le_bytes(),
    ]
    .concat();
    assert!(matches!(
        read_picture(&short),
        Err(LoadError::Short { length: 0, .. })
    ));
}

#[test]
fn premultiplied_colour_is_scaled_by_its_alpha() {
    let mut picture = Picture {
        width: 2,
        height: 1,
        pixels: vec![255, 128, 0, 128, 10, 20, 30, 0],
        drawing: false,
    };
    picture.premultiply();
    assert_eq!(picture.pixels, [128, 64, 0, 128, 0, 0, 0, 0]);
}

#[test]
fn load_bytes_refuses_input_over_limit() {
    use std::{
        future::Future,
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Waker},
    };

    let oversized: Arc<[u8]> = vec![0_u8; super::MAX_ENCODED_BYTES + 1].into();
    let mut fut = pin!(super::load_bytes(oversized, None, None));
    let mut cx = Context::from_waker(Waker::noop());
    let Poll::Ready(Err(LoadError::Refused(_))) = fut.as_mut().poll(&mut cx) else {
        panic!("expected immediate LoadError::Refused for oversized input");
    };
}

#[test]
fn load_opens_file_off_main_thread() {
    use std::{
        future::Future,
        path::Path,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let missing = Path::new("/nonexistent/meridian-picture-off-thread-check");
    let mut fut = pin!(super::load_frames(missing, None));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        matches!(fut.as_mut().poll(&mut cx), Poll::Pending),
        "opening and statting a picture file must yield to off_thread"
    );
}

#[test]
fn load_error_messages_include_recovery_and_stderr_detail() {
    use std::{os::unix::process::ExitStatusExt, path::PathBuf};

    let missing = LoadError::Loader {
        program: PathBuf::from("/usr/libexec/meridian-picture-loader"),
        error: std::io::Error::from(std::io::ErrorKind::NotFound),
    }
    .to_string();
    assert!(missing.contains("/usr/libexec/meridian-picture-loader"));
    assert!(missing.contains("install meridian-picture-loader"));
    assert!(missing.contains("MERIDIAN_PICTURE_LOADER"));

    let ended_with_detail = LoadError::Ended {
        status: std::process::ExitStatus::from_raw(2 << 8),
        detail: "seccomp blocked syscall".to_owned(),
    }
    .to_string();
    assert!(ended_with_detail.contains("seccomp blocked syscall"));

    let ended_plain = LoadError::Ended {
        status: std::process::ExitStatus::from_raw(9),
        detail: String::new(),
    }
    .to_string();
    assert!(ended_plain.starts_with("picture loader exited with "));
    assert!(!ended_plain.ends_with(": "));

    let short = LoadError::Short {
        width: 4,
        height: 4,
        length: 8,
    }
    .to_string();
    assert!(short.contains("truncated or invalid image data"));
    assert!(short.contains("4x4 pixels, 8 bytes"));
}

#[test]
fn taken_rejects_overflowing_dimensions() {
    let header = [
        0x8000_0000_u32.to_le_bytes(),
        0x8000_0000_u32.to_le_bytes(),
        0_u32.to_le_bytes(),
    ]
    .concat();
    assert!(matches!(
        read_picture(&header),
        Err(LoadError::Short {
            width: 0x8000_0000,
            height: 0x8000_0000,
            length: 0,
        })
    ));
}

#[test]
fn taken_rejects_zero_dimensions() {
    for (width, height) in [(0_u32, 1_u32), (1, 0), (0, 0)] {
        let header = [
            width.to_le_bytes(),
            height.to_le_bytes(),
            0_u32.to_le_bytes(),
        ]
        .concat();
        assert!(
            matches!(
                read_picture(&header),
                Err(LoadError::Short {
                    width: got_width,
                    height: got_height,
                    length: 0,
                }) if got_width == width && got_height == height
            ),
            "{width}x{height} should be rejected"
        );
    }
}

#[test]
fn read_picture_caps_stream_read_at_limit() {
    use std::io::Cursor;

    let mut stream = [
        2_u32.to_le_bytes(),
        2_u32.to_le_bytes(),
        0_u32.to_le_bytes(),
    ]
    .concat();
    stream.extend(vec![9_u8; 256]);
    let mut cursor = Cursor::new(stream);
    let result = read_picture_with_limit(&mut cursor, 16).expect("cursor read");
    assert!(matches!(
        result,
        Err(LoadError::Short {
            width: 2,
            height: 2,
            length: 17,
        })
    ));
    assert_eq!(cursor.position(), 12 + 16 + 1);
}

#[test]
fn open_regular_file_rejects_missing_and_directory_off_thread() {
    use std::{cell::RefCell, rc::Rc};

    let dir = TestDir::new("open-regular");
    let missing = dir.0.join("missing.png");
    let mut running = meridian_loop::Loop::new().expect("loop");
    let outcomes = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&outcomes);
    let dir_path = dir.0.clone();
    meridian_loop::spawn(async move {
        let missing_err = super::open_regular_file(&missing).await.err();
        let dir_err = super::open_regular_file(&dir_path).await.err();
        recorded.borrow_mut().push((
            matches!(missing_err, Some(LoadError::File(_))),
            matches!(dir_err, Some(LoadError::NotFile)),
        ));
    });
    running.turn_until(|| !outcomes.borrow().is_empty());
    assert_eq!(*outcomes.borrow(), [(true, true)]);
}

#[test]
fn frames_taken_rejects_frame_count_past_cap() {
    let count = 4097_u32;
    let mut written: Vec<u8> = [1_u32, 1, 0, count, 1, 1]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    for _ in 0..count {
        written.extend_from_slice(&40_u32.to_le_bytes());
        written.extend_from_slice(&[1, 2, 3, 4]);
    }
    assert!(
        matches!(frames_taken(&written), Err(LoadError::Short { .. })),
        "frame counts past MAX_ANIMATION_FRAMES must be rejected"
    );
}

#[test]
fn frames_taken_rejects_overflowing_dimensions() {
    let written: Vec<u8> = [0x8000_0000_u32, 0x8000_0000, 0, 1, 1, 1, 40]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    assert!(matches!(
        frames_taken(&written),
        Err(LoadError::Short {
            width: 0x8000_0000,
            height: 0x8000_0000,
            length: 24,
        })
    ));
}

#[test]
fn frames_taken_rejects_zero_dimensions() {
    for (width, height) in [(0_u32, 1_u32), (1, 0), (0, 0)] {
        let written: Vec<u8> = [width, height, 0, 1, 1, 1, 40]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        assert!(
            matches!(
                frames_taken(&written),
                Err(LoadError::Short {
                    width: got_width,
                    height: got_height,
                    length: 24,
                }) if got_width == width && got_height == height
            ),
            "{width}x{height} should be rejected"
        );
    }
}

#[test]
fn pixel_bytes_enforces_decoded_limit() {
    assert_eq!(pixel_bytes(16_384, 16_384), Some(1 << 30));
    assert_eq!(pixel_bytes(16_385, 16_384), None);
    assert_eq!(pixel_bytes(0x8000_0000, 0x8000_0000), None);
    assert_eq!(pixel_bytes(0, 1), None);
}

struct TestDir(std::path::PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "meridian-picture-test-{label}-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("test dir created");
        Self(path)
    }

    fn subdir(&self, name: &str, mode: u32) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = self.0.join(name);
        std::fs::create_dir_all(&dir).expect("subdir created");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode))
            .expect("dir permissions set");
        dir
    }

    fn write_loader(dir: &std::path::Path, mode: u32) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let file = dir.join(super::LOADER_NAME);
        std::fs::write(&file, b"#!/bin/sh\n").expect("loader written");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))
            .expect("file permissions set");
        file
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn loader_resolution_respects_precedence_and_trusts_only_safe_executables() {
    use std::{ffi::OsStr, path::Path};

    let root = TestDir::new("loader");
    let euid = rustix::process::geteuid().as_raw();
    let flatpak_dir = root.subdir("flatpak", 0o755);
    let libexec_dir = root.subdir("libexec", 0o755);
    let exe_dir = root.subdir("exe", 0o755);
    let empty_dir = root.subdir("empty", 0o755);
    let flatpak_loader = TestDir::write_loader(&flatpak_dir, 0o755);
    let libexec_loader = TestDir::write_loader(&libexec_dir, 0o755);
    let exe_loader = TestDir::write_loader(&exe_dir, 0o755);
    let current_exe = exe_dir.join("app-bin");

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: Some(OsStr::new("/custom/loader")),
            flatpak_libexec: Some(&flatpak_dir),
            libexec_dir: &libexec_dir,
            fallback_libexec_dirs: &[],
            current_exe: Some(&current_exe),
            path_env: None,
            euid,
        }),
        Path::new("/custom/loader")
    );

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: Some(OsStr::new("")),
            flatpak_libexec: Some(&flatpak_dir),
            libexec_dir: &libexec_dir,
            fallback_libexec_dirs: &[],
            current_exe: Some(&current_exe),
            path_env: None,
            euid,
        }),
        flatpak_loader
    );

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &libexec_dir,
            fallback_libexec_dirs: &[],
            current_exe: Some(&current_exe),
            path_env: None,
            euid,
        }),
        libexec_loader
    );

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &empty_dir,
            fallback_libexec_dirs: &[],
            current_exe: Some(&current_exe),
            path_env: None,
            euid,
        }),
        exe_loader
    );

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &empty_dir,
            fallback_libexec_dirs: &[],
            current_exe: None,
            path_env: None,
            euid,
        }),
        empty_dir.join(super::LOADER_NAME)
    );

    let first_fallback = root.subdir("usr-lib-meridian", 0o755);
    let second_fallback = root.subdir("usr-lib", 0o755);
    let second_loader = TestDir::write_loader(&second_fallback, 0o755);
    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &empty_dir,
            fallback_libexec_dirs: &[first_fallback.as_path(), second_fallback.as_path()],
            current_exe: None,
            path_env: None,
            euid,
        }),
        second_loader
    );
    let first_loader = TestDir::write_loader(&first_fallback, 0o755);
    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &empty_dir,
            fallback_libexec_dirs: &[first_fallback.as_path(), second_fallback.as_path()],
            current_exe: None,
            path_env: None,
            euid,
        }),
        first_loader
    );
}

const SHELL: &str = "/bin/sh";
// Atomic rename avoids reading a partial PID, and exec avoids leaving an orphan sleep child.
const SLEEPING_LOADER_SCRIPT: &str =
    "tmp=\"$1.tmp\"\nprintf '%s\\n' \"$$\" > \"$tmp\"\nmv \"$tmp\" \"$1\"\nexec sleep 60\n";
// Safety cap so a child that fails to start cannot stall the readiness-driven timeout test forever.
const PID_READY_TIMEOUT: Duration = Duration::from_secs(5);

fn sh_args(script: &str, extra: &[&str]) -> Vec<String> {
    ["-c", script, "sh"]
        .into_iter()
        .chain(extra.iter().copied())
        .map(str::to_owned)
        .collect()
}

fn write_input(dir: &std::path::Path) -> std::path::PathBuf {
    let input_path = dir.join("input.bin");
    std::fs::write(&input_path, b"payload").expect("write input");
    input_path
}

async fn wait_for_pid_file(pid_file: std::path::PathBuf) {
    let cap = std::time::Instant::now() + PID_READY_TIMEOUT;
    while !pid_file.exists() && std::time::Instant::now() < cap {
        async_io::Timer::after(Duration::from_millis(5)).await;
    }
}

#[test]
fn run_loader_bounds_stderr_from_spamming_loader() {
    use std::{cell::RefCell, path::PathBuf, rc::Rc};

    let dir = TestDir::new("stderr-cap");
    let input_path = write_input(&dir.0);
    let args = sh_args(
        "trap '' PIPE\nhead -c 262144 /dev/zero | tr '\\0' 'x' >&2\nexit 1\n",
        &[],
    );

    let mut running = meridian_loop::Loop::new().expect("loop");
    let result: Rc<RefCell<Option<Result<std::fs::File, LoadError>>>> = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&result);
    meridian_loop::spawn(async move {
        let file = std::fs::File::open(&input_path).expect("open input");
        let outcome =
            super::run_loader_program(PathBuf::from(SHELL), file, &args, super::LOADER_TIMEOUT)
                .await;
        *slot.borrow_mut() = Some(outcome);
    });
    running.turn_until(|| result.borrow().is_some());
    match result.borrow_mut().take().expect("result") {
        Err(LoadError::Refused(detail)) => {
            assert_eq!(detail.len(), super::MAX_LOADER_STDERR_BYTES);
            assert!(detail.bytes().all(|b| b == b'x'));
        }
        other => panic!("expected capped LoadError::Refused, got {other:?}"),
    }
}

#[test]
fn loader_path_fallback_skips_relative_world_writable_and_non_executable_entries() {
    let root = TestDir::new("path");
    let euid = rustix::process::geteuid().as_raw();
    let empty_dir = root.subdir("empty", 0o755);
    let world_dir = root.subdir("world", 0o777);
    let decoy_dir = root.subdir("decoy", 0o755);
    let trusted_mode = if euid == 0 { 0o755 } else { 0o775 };
    let trusted_dir = root.subdir("trusted", trusted_mode);
    let strict_dir = root.subdir("strict", 0o755);
    let _world_loader = TestDir::write_loader(&world_dir, 0o755);
    let _decoy_loader = TestDir::write_loader(&decoy_dir, 0o644);
    let trusted_loader = TestDir::write_loader(&trusted_dir, 0o755);
    let strict_loader = TestDir::write_loader(&strict_dir, 0o755);

    let path_env = std::env::join_paths([
        std::path::PathBuf::new(),
        std::path::PathBuf::from("."),
        std::path::PathBuf::from("relative/bin"),
        world_dir,
        decoy_dir,
        trusted_dir,
    ])
    .expect("joined PATH");

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &empty_dir,
            fallback_libexec_dirs: &[],
            current_exe: None,
            path_env: Some(path_env.as_os_str()),
            euid,
        }),
        trusted_loader
    );

    assert_eq!(
        super::loader_from(&super::LoaderEnv {
            env_override: None,
            flatpak_libexec: None,
            libexec_dir: &empty_dir,
            fallback_libexec_dirs: &[],
            current_exe: None,
            path_env: Some(strict_dir.as_os_str()),
            euid,
        }),
        strict_loader
    );
}

#[test]
fn trusted_dir_metadata_checks_owner_and_write_bits() {
    assert!(!super::is_trusted_dir_metadata(false, 0, 0o755, 1000));
    assert!(super::is_trusted_dir_metadata(true, 0, 0o755, 1000));
    assert!(!super::is_trusted_dir_metadata(true, 0, 0o775, 1000));
    assert!(!super::is_trusted_dir_metadata(true, 0, 0o757, 1000));
    assert!(super::is_trusted_dir_metadata(true, 1000, 0o755, 1000));
    assert!(super::is_trusted_dir_metadata(true, 1000, 0o775, 1000));
    assert!(!super::is_trusted_dir_metadata(true, 1000, 0o757, 1000));
    assert!(!super::is_trusted_dir_metadata(true, 1001, 0o755, 1000));
}

#[test]
fn run_loader_times_out_stalled_helper_and_releases_turn() {
    let root = TestDir::new("timeout");
    let input_path = write_input(&root.0);
    let args = sh_args("exec sleep 60", &[]);

    let mut running = meridian_loop::Loop::new().expect("loop");
    let outcome = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = std::rc::Rc::clone(&outcome);
    let file = std::fs::File::open(&input_path).expect("open input");
    meridian_loop::spawn(async move {
        let result = super::run_loader_program(
            std::path::PathBuf::from(SHELL),
            file,
            &args,
            Duration::from_millis(80),
        )
        .await;
        // Verify Turn permit was released by acquiring a fresh Turn immediately.
        let _turn = super::Turn::taken().await;
        *slot.borrow_mut() = Some(result);
    });
    running.turn_until(|| outcome.borrow().is_some());
    let result = outcome.borrow_mut().take().expect("result set");
    assert!(
        matches!(result, Err(LoadError::TimedOut)),
        "expected TimedOut, got {result:?}"
    );
}

fn read_pid_file(path: &std::path::Path) -> u32 {
    std::fs::read_to_string(path)
        .expect("read pid file")
        .trim()
        .parse()
        .expect("parse pid")
}

fn proc_state(pid: u32) -> Option<String> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find(|line| line.starts_with("State:"))
        .map(str::to_owned)
        .or_else(|| Some("State:\tunknown".to_owned()))
}

#[test]
fn run_loader_reaps_child_when_future_is_dropped() {
    let root = TestDir::new("drop-reap");
    let input_path = write_input(&root.0);
    let pid_file = root.0.join("child.pid");
    let pid_arg = pid_file.to_string_lossy().into_owned();
    let args = sh_args(SLEEPING_LOADER_SCRIPT, &[&pid_arg]);

    let mut running = meridian_loop::Loop::new().expect("loop");
    let file = std::fs::File::open(&input_path).expect("open input");
    let task = meridian_loop::Task::start(async move {
        let _ = super::run_loader_program(
            std::path::PathBuf::from(SHELL),
            file,
            &args,
            Duration::from_secs(30),
        )
        .await;
    });
    running.turn_until(|| pid_file.exists());
    let pid = read_pid_file(&pid_file);
    let proc_dir = std::path::PathBuf::from(format!("/proc/{pid}"));
    assert!(
        proc_dir.exists(),
        "loader {pid} should be running before drop"
    );

    drop(task);
    running.settle().expect("loop settle");

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while proc_dir.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !proc_dir.exists(),
        "dropped loader {pid} was not reaped (status: {:?})",
        proc_state(pid)
    );
}

#[test]
fn run_loader_reaps_child_before_returning_timed_out() {
    let root = TestDir::new("timeout-reap");
    let input_path = write_input(&root.0);
    let pid_file = root.0.join("child.pid");
    let pid_arg = pid_file.to_string_lossy().into_owned();
    let args = sh_args(SLEEPING_LOADER_SCRIPT, &[&pid_arg]);

    let mut running = meridian_loop::Loop::new().expect("loop");
    let outcome = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = std::rc::Rc::clone(&outcome);
    let file = std::fs::File::open(&input_path).expect("open input");
    meridian_loop::spawn(async move {
        let result = super::run_loader_until(
            std::path::PathBuf::from(SHELL),
            file,
            &args,
            wait_for_pid_file(pid_file.clone()),
        )
        .await;
        let pid = read_pid_file(&pid_file);
        let still_present = std::path::Path::new(&format!("/proc/{pid}")).exists();
        let state = still_present.then(|| proc_state(pid)).flatten();
        let _turn = super::Turn::taken().await;
        *slot.borrow_mut() = Some((result, pid, still_present, state));
    });
    running.turn_until(|| outcome.borrow().is_some());
    let (result, pid, still_present, state) = outcome.borrow_mut().take().expect("result set");
    assert!(
        matches!(result, Err(LoadError::TimedOut)),
        "expected TimedOut, got {result:?}"
    );
    assert!(
        !still_present,
        "timed-out loader {pid} must be reaped before returning TimedOut (status: {state:?})"
    );
}
