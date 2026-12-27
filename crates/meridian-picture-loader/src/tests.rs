use super::{Asked, Kind, asked, covering, fitted, kind};

#[test]
fn a_picture_is_told_apart_by_its_first_bytes() {
    assert_eq!(kind(b"\xFF\x0Aabc"), Kind::JpegXl);
    assert_eq!(kind(b"\0\0\0\x0cJXL \r\n\x87\nrest"), Kind::JpegXl);
    assert_eq!(kind(b"\xEF\xBB\xBF  <?xml?><svg/>"), Kind::Drawing);
    assert_eq!(kind(b"\x1F\x8B\x08"), Kind::Drawing);
    assert_eq!(kind(b"\0\0\0\x14ftypheic\0\0\0\0mif1"), Kind::Heif);
    assert_eq!(
        kind(b"\0\0\0\x10ftypmp42heic"),
        Kind::Raster,
        "a version is no brand"
    );
    assert_eq!(kind(b"\x89PNG\r\n"), Kind::Raster);
    assert_eq!(kind(b"<html><body>no drawing</body>"), Kind::Raster);
}

#[test]
fn the_sizes_are_asked_for_in_any_order() {
    let given = |arguments: &[&str]| asked(arguments.iter().map(ToString::to_string));
    assert_eq!(given(&[]), Ok(Asked::default()));
    assert_eq!(
        given(&["--drawn", "96", "--largest", "64"]),
        Ok(Asked {
            largest: Some(64),
            drawn: Some(96),
            cover: None,
            frames: false,
            batch: false,
            ready: false,
            idle_ms: None,
        })
    );
    assert_eq!(
        given(&["--batch"]),
        Ok(Asked {
            batch: true,
            ..Asked::default()
        })
    );
    assert_eq!(
        given(&["--batch", "--ready", "--idle-ms", "150"]),
        Ok(Asked {
            batch: true,
            ready: true,
            idle_ms: Some(150),
            ..Asked::default()
        })
    );
    assert!(given(&["--idle-ms", "0"]).is_err());
    assert!(given(&["--idle-ms", "999999"]).is_err());
    assert!(given(&["--idle-ms", "abc"]).is_err());
    assert_eq!(
        given(&["--cover", "2880x1800"]),
        Ok(Asked {
            cover: Some((2880, 1800)),
            ..Asked::default()
        })
    );
    assert_eq!(
        given(&["--frames", "--largest", "64"]),
        Ok(Asked {
            largest: Some(64),
            frames: true,
            ..Asked::default()
        })
    );
    assert!(given(&["--cover", "2880"]).is_err());
    assert!(given(&["--cover", "0x1800"]).is_err());
    assert!(given(&["--drawn", "0"]).is_err());
    assert!(given(&["--drawn"]).is_err());
    assert!(given(&["--wide", "2"]).is_err());
}

#[test]
fn a_picture_is_fitted_within_its_longest_side() {
    assert_eq!(fitted((400, 200), 100), Some((100, 50)));
    assert_eq!(fitted((200, 400), 100), Some((50, 100)));
    assert_eq!(fitted((100, 1), 10), Some((10, 1)));
    assert_eq!(fitted((80, 60), 100), None);
}

#[test]
fn a_picture_is_shrunk_to_just_cover_what_is_asked() {
    // A square over a landscape display is as wide as the display.
    assert_eq!(covering((4096, 4096), (2880, 1800)), Some((2880, 2880)));
    // A wide picture over the same is as high, its width rounded up.
    assert_eq!(covering((5000, 2000), (2880, 1800)), Some((4500, 1800)));
    assert_eq!(covering((3001, 2000), (1500, 1000)), Some((1501, 1000)));
    assert_eq!(covering((2880, 1800), (2880, 1800)), None, "covers already");
    assert_eq!(covering((1000, 800), (2880, 1800)), None, "never enlarged");
}

fn png_chunk(kind: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut crc = 0xffff_ffff_u32;
    for &byte in kind.iter().chain(payload) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    let mut out = Vec::with_capacity(12 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(payload);
    out.extend_from_slice(&(!crc).to_be_bytes());
    out
}

fn oversized_gif(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = Vec::from(&b"GIF89a"[..]);
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0x3b]);
    bytes
}

fn oversized_apng(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::from([137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&png_chunk(*b"IHDR", &ihdr));
    let mut actl = Vec::with_capacity(8);
    actl.extend_from_slice(&2_u32.to_be_bytes());
    actl.extend_from_slice(&0_u32.to_be_bytes());
    bytes.extend_from_slice(&png_chunk(*b"acTL", &actl));
    bytes.extend_from_slice(&png_chunk(*b"IDAT", &[]));
    bytes.extend_from_slice(&png_chunk(*b"IEND", &[]));
    bytes
}

fn oversized_animated_webp(width: u32, height: u32) -> Vec<u8> {
    let mut body = Vec::from(&b"WEBP"[..]);
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&10_u32.to_le_bytes());
    body.extend_from_slice(&[0x02, 0, 0, 0]);
    body.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
    body.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
    body.extend_from_slice(b"ANIM");
    body.extend_from_slice(&6_u32.to_le_bytes());
    body.extend_from_slice(&[0; 6]);
    body.extend_from_slice(b"ANMF");
    body.extend_from_slice(&24_u32.to_le_bytes());
    body.extend_from_slice(&[0; 16]);
    body.extend_from_slice(b"VP8L");
    body.extend_from_slice(&0_u32.to_le_bytes());
    let mut bytes = Vec::with_capacity(8 + body.len());
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&body);
    bytes
}

#[test]
fn moving_rejects_oversized_animated_headers() {
    let gif = oversized_gif(20_000, 20_000);
    assert!(
        super::moving(&gif).is_err(),
        "oversized GIF must be rejected before decoding frames"
    );
    let apng = oversized_apng(20_000, 20_000);
    assert!(
        matches!(
            super::moving(&apng),
            Err(super::LoaderError::TooManyPixels {
                width: 20_000,
                height: 20_000,
            })
        ),
        "oversized APNG must be rejected with TooManyPixels before decoding frames"
    );
    let webp = oversized_animated_webp(20_000, 20_000);
    assert!(
        matches!(
            super::moving(&webp),
            Err(super::LoaderError::TooManyPixels {
                width: 20_000,
                height: 20_000,
            })
        ),
        "oversized animated WebP must be rejected with TooManyPixels before decoding frames"
    );
}

#[test]
fn collect_frames_rejects_oversized_first_frame_and_truncates_later_frames() {
    use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};

    let mut gif_bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut gif_bytes);
        let make_frame = |color| {
            Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba(color)),
                0,
                0,
                Delay::from_numer_denom_ms(40, 1),
            )
        };
        encoder
            .encode_frames([make_frame([255, 0, 0, 255]), make_frame([0, 0, 255, 255])])
            .expect("encoded test gif");
    }

    let frames_iter = super::moving(&gif_bytes)
        .expect("gif opens")
        .expect("gif is animated");
    let rejected = super::collect_frames(frames_iter, &Asked::default(), 1, 32);
    assert!(matches!(
        rejected,
        Err(super::LoaderError::TooManyPixels {
            width: 4,
            height: 4,
        })
    ));

    let frames_iter = super::moving(&gif_bytes)
        .expect("gif opens")
        .expect("gif is animated");
    let (own, kept) =
        super::collect_frames(frames_iter, &Asked::default(), 1, 64).expect("first frame fits");
    assert_eq!(own, (4, 4));
    assert_eq!(kept.len(), 1);
}

#[test]
fn collect_frames_caps_tiny_animation_frame_count() {
    use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};

    let mut gif_bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut gif_bytes);
        let pixel = RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, 255]));
        let frames = (0..4150)
            .map(|_| Frame::from_parts(pixel.clone(), 0, 0, Delay::from_numer_denom_ms(10, 1)));
        encoder.encode_frames(frames).expect("encoded 1x1 gif");
    }

    let frames_iter = super::moving(&gif_bytes)
        .expect("gif opens")
        .expect("gif is animated");
    let (own, kept) = super::collect_frames(frames_iter, &Asked::default(), 1, super::MAX_FRAMES)
        .expect("capped frames");
    assert_eq!(own, (1, 1));
    assert_eq!(kept.len(), 4096);
}

#[test]
fn checked_decoded_bytes_validates_channels_overflow_and_rgba_cap() {
    assert!(matches!(
        super::checked_decoded_bytes(4, 4, 0),
        Err(super::LoaderError::Channels(0))
    ));
    assert!(matches!(
        super::checked_decoded_bytes(4, 4, 5),
        Err(super::LoaderError::Channels(5))
    ));
    assert!(matches!(
        super::checked_decoded_bytes(0, 10, 4),
        Err(super::LoaderError::TooManyPixels {
            width: 0,
            height: 10,
        })
    ));
    assert!(matches!(
        super::checked_decoded_bytes(16_385, 16_385, 1),
        Err(super::LoaderError::TooManyPixels {
            width: 16_385,
            height: 16_385,
        })
    ));
    assert!(matches!(
        super::checked_decoded_bytes(u32::MAX, u32::MAX, 4),
        Err(super::LoaderError::TooManyPixels { .. })
    ));
    assert_eq!(
        super::checked_decoded_bytes(16_384, 16_384, 1).expect("max grayscale fits"),
        268_435_456
    );
    assert_eq!(
        super::checked_decoded_bytes(16_384, 16_384, 4).expect("max rgba fits"),
        1_073_741_824
    );
}

#[test]
fn batch_mode_decodes_rasters_and_flags_svg_unsupported() {
    use image::{ImageFormat, Rgba, RgbaImage};

    let mut png = std::io::Cursor::new(Vec::new());
    RgbaImage::from_pixel(16, 8, Rgba([10, 20, 30, 255]))
        .write_to(&mut png, ImageFormat::Png)
        .expect("png");
    let reply = super::decode_batch_item(png.into_inner(), Some(8), None, 1);
    match reply {
        super::BatchReply::Ok(picture) => {
            assert_eq!((picture.width, picture.height), (8, 4));
            assert_eq!(picture.pixels.len(), 8 * 4 * 4);
        }
        _ => panic!("expected Ok batch reply for small PNG"),
    }

    assert!(matches!(
        super::decode_batch_item(b"<svg width=\"16\" height=\"16\"/>".to_vec(), None, None, 1),
        super::BatchReply::Unsupported
    ));
    assert!(matches!(
        super::decode_batch_item(b"not-an-image".to_vec(), None, None, 1),
        super::BatchReply::Error(_)
    ));
}

#[test]
fn argument_errors_use_distinct_exit_code() {
    assert_eq!(
        super::exit_code_for_error(&super::LoaderError::Argument(
            super::ArgumentError::Unknown("--batch".to_owned()),
        )),
        std::process::ExitCode::from(super::EXIT_BAD_ARGUMENT)
    );
    assert_eq!(
        super::exit_code_for_error(&super::LoaderError::NoFrames),
        std::process::ExitCode::FAILURE
    );
}

#[test]
fn batch_loop_decodes_request_stream_without_hanging() {
    use image::{ImageFormat, Rgba, RgbaImage};

    let mut png = std::io::Cursor::new(Vec::new());
    RgbaImage::from_pixel(4, 2, Rgba([1, 2, 3, 255]))
        .write_to(&mut png, ImageFormat::Png)
        .expect("png");
    let png = png.into_inner();

    let mut input = Vec::new();
    for word in [u32::try_from(png.len()).expect("len"), 0_u32, 0_u32] {
        input.extend_from_slice(&word.to_le_bytes());
    }
    input.extend_from_slice(&png);

    let mut output = Vec::new();
    super::run_batch_loop(
        &mut std::io::Cursor::new(input),
        |reply| super::write_batch_response(&mut output, reply),
        1,
        || Ok(true),
    )
    .expect("batch loop");
    assert_eq!(output.len(), 20 + 4 * 2 * 4);
    assert_eq!(
        u32::from_le_bytes(output[0..4].try_into().expect("status")),
        0
    );
    assert_eq!(
        u32::from_le_bytes(output[4..8].try_into().expect("width")),
        4
    );
    assert_eq!(
        u32::from_le_bytes(output[8..12].try_into().expect("height")),
        2
    );
}

#[test]
#[cfg(any(
    target_arch = "x86_64",
    target_arch = "aarch64",
    target_arch = "riscv64"
))]
fn batch_worker_announces_ready_and_exits_after_idle_timeout() {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    const ENV_KEY: &str = "MERIDIAN_PICTURE_LOADER_TEST_BATCH_IDLE";
    if std::env::var_os(ENV_KEY).is_some() {
        super::run_batch(true, Duration::from_millis(80)).expect("batch run");
        return;
    }
    let mut child = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "tests::batch_worker_announces_ready_and_exits_after_idle_timeout",
            "--test-threads",
            "1",
            "--nocapture",
        ])
        .env(ENV_KEY, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn child");
    // Hold stdin open so only the idle timeout can terminate the worker.
    let _keep_stdin_open = child.stdin.take().expect("stdin");
    let mut stdout = child.stdout.take().expect("stdout");

    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll child") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("sandboxed batch worker did not exit after idle timeout");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "expected clean idle exit, got {status}");
    let mut output = Vec::new();
    stdout.read_to_end(&mut output).expect("read stdout");
    assert!(
        output
            .windows(super::BATCH_READY_MAGIC.len())
            .any(|window| window == super::BATCH_READY_MAGIC),
        "expected startup ready handshake in stdout"
    );
}
#[test]
fn read_stdin_bounded_rejects_input_exceeding_limit() {
    let exact = super::read_stdin_bounded(std::io::Cursor::new(vec![1_u8; 16]), 16)
        .expect("input at exact limit succeeds");
    assert_eq!(exact.len(), 16);

    let err = super::read_stdin_bounded(std::io::Cursor::new(vec![1_u8; 17]), 16)
        .expect_err("input exceeding limit must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn raster_applies_embedded_icc_profile_to_srgb() {
    use image::{ColorType, ImageEncoder, codecs::png::PngEncoder};

    let profile = moxcms::ColorProfile::new_adobe_rgb();
    let icc = profile.encode().expect("encode AdobeRGB ICC");
    let raw = [60_u8, 200, 60, 255];

    let mut png_bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut png_bytes);
    encoder.set_icc_profile(icc.clone()).expect("set icc");
    encoder
        .write_image(&raw, 1, 1, ColorType::Rgba8.into())
        .expect("encode png");

    let decoded = super::raster(png_bytes).expect("decode icc png");
    let transform = profile
        .create_transform_8bit(
            moxcms::Layout::Rgba,
            &moxcms::ColorProfile::new_srgb(),
            moxcms::Layout::Rgba,
            moxcms::TransformOptions::default(),
        )
        .expect("transform");
    let mut expected = [0_u8; 4];
    transform.transform(&raw, &mut expected).expect("convert");
    assert_ne!(
        expected, raw,
        "sanity check: AdobeRGB sample must differ from sRGB"
    );
    assert_eq!(
        decoded.pixels, expected,
        "raster decode must convert embedded ICC profile to sRGB"
    );
}
