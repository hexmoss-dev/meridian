use std::thread;

use super::*;

#[test]
fn extract_poster_errors_cleanly_on_missing_file() {
    let err = extract_poster("/nonexistent/meridian-media-test.mp4");
    assert!(matches!(err, Err(VideoError::Media(_))));
}

#[test]
fn poster_to_png_applies_transform_and_produces_readable_dimensions() {
    let mut rgba = vec![0u8; 4 * 2 * 4];
    rgba[0..4].copy_from_slice(&[255, 0, 0, 255]);
    let poster = PosterFrame {
        width: 4,
        height: 2,
        transform: Transform::_90,
        duration: Duration::from_secs(5),
        rgba,
    };
    let png_bytes = poster.to_png().expect("png encoded");
    assert_eq!(meridian_picture::dimensions(&png_bytes), Some((2, 4)));
}

#[test]
fn read_poster_slot_reads_linear_dmabuf_nv12() {
    use meridian_media::{
        container::{MediaVideoTrack, VideoCodec},
        decode::DecodeError,
        gpu::{ColorEncoding, Planes},
        mp4::Orientation,
        nal::ParameterSets,
    };
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::{io::Write, os::fd::OwnedFd};

    struct StubDmabufDecoder(Vec<Planes>);
    impl Decoder for StubDmabufDecoder {
        fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
            None
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::empty()
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Accepted)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&self.0)
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(Some((0, 0)))
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
        fn flush(&mut self) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    let mut nv12 = vec![126u8; 4 * 2];
    nv12.extend(std::iter::repeat_n(128u8, 4));
    let fd = memfd_create("poster-nv12-test", MemfdFlags::CLOEXEC).expect("memfd");
    let mut file = std::fs::File::from(fd);
    file.write_all(&nv12).expect("write");
    let decoder = StubDmabufDecoder(vec![Planes {
        fourcc: crate::camera::CameraPixelFormat::Nv12.drm_fourcc(),
        modifier: 0,
        width: 4,
        height: 2,
        planes: vec![(OwnedFd::from(file), 0, 4)],
        encoding: ColorEncoding::default(),
    }]);
    let index = MediaIndex::from_tracks(
        MediaVideoTrack {
            codec: VideoCodec::H264,
            width: 4,
            height: 2,
            orientation: Orientation::Normal,
            nal_length_size: 4,
            parameter_sets: ParameterSets::default(),
            parameter_sets_annex_b: Vec::new(),
            duration: Duration::from_secs(3),
            samples: Vec::new(),
        },
        Vec::new(),
    );
    let poster = read_poster_slot(&decoder, 0, &index).expect("dmabuf poster");
    assert_eq!((poster.width, poster.height), (4, 2));
    assert_eq!(poster.duration, Duration::from_secs(3));
    assert_eq!(poster.rgba.len(), 4 * 2 * 4);
    assert_eq!(poster.rgba[3], 0xff);
    assert!((120..=136).contains(&poster.rgba[0]));
}

#[test]
fn poll_decoder_until_waits_past_single_slice_for_async_readiness() {
    use meridian_media::decode::DecodeError;
    use std::{
        io::Write,
        os::{
            fd::{AsFd, BorrowedFd},
            unix::net::UnixStream,
        },
    };

    struct SocketDecoder(UnixStream);
    impl Decoder for SocketDecoder {
        fn ready_on(&self) -> Option<BorrowedFd<'_>> {
            Some(self.0.as_fd())
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::IN
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Full)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(None)
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
        fn flush(&mut self) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    let (reader, mut writer) = UnixStream::pair().expect("socket pair");
    let decoder = SocketDecoder(reader);
    let signaler = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        writer.write_all(&[1]).expect("signal decoder fd");
    });
    let ready = poll_decoder_until(&decoder, Instant::now() + Duration::from_millis(400));
    signaler.join().expect("signaler");
    assert!(ready);

    let (idle_reader, _idle_writer) = UnixStream::pair().expect("idle socket pair");
    let idle = SocketDecoder(idle_reader);
    assert!(!poll_decoder_until(
        &idle,
        Instant::now() + Duration::from_millis(30)
    ));
}

#[test]
fn extract_poster_falls_back_to_libavformat_for_avi_and_mpeg_ts() {
    if !meridian_media::avformat::available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");

    let avi = dir.path().join("green.avi");
    if fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=64x48:d=0.3:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.3",
            "-c:v",
            "mpeg4",
            "-c:a",
            "mp2",
        ],
        &avi,
    ) {
        assert!(
            MediaIndex::open(&avi).is_err(),
            "AVI must use fallback demuxer"
        );
        let poster = extract_poster(&avi).expect("extract AVI poster");
        assert_eq!((poster.width, poster.height), (64, 48));
        assert!(poster.duration >= Duration::from_millis(200));
        assert_eq!(poster.rgba.len(), 64 * 48 * 4);
        assert!(poster.rgba[1] > poster.rgba[0] && poster.rgba[1] > poster.rgba[2]);
        let png = poster.to_png().expect("encode AVI poster PNG");
        assert_eq!(meridian_picture::dimensions(&png), Some((64, 48)));
    }

    let ts = dir.path().join("blue.ts");
    if fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x48:d=0.3:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.3",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &ts,
    ) {
        assert!(
            MediaIndex::open(&ts).is_err(),
            "MPEG-TS must use fallback demuxer"
        );
        let poster = extract_poster(&ts).expect("extract MPEG-TS poster");
        assert_eq!((poster.width, poster.height), (64, 48));
        assert_eq!(poster.rgba.len(), 64 * 48 * 4);
        assert!(poster.rgba[2] > poster.rgba[0] && poster.rgba[2] > poster.rgba[1]);
    }
}
