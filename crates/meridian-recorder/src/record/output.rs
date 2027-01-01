use std::{
    fs::File,
    io::{self, BufWriter},
    path::{Path, PathBuf},
    time::Duration,
};

use meridian_media::Encoded;

use crate::{
    mp4::{Mp4, PatchWrite},
    sound,
};

use super::{
    RecordError,
    clock::{FrameClock, PreOriginAudio},
};

pub(super) struct LazyFile {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
    flushed_media: bool,
}

impl LazyFile {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            writer: None,
            flushed_media: false,
        }
    }

    fn open(&mut self) -> io::Result<&mut BufWriter<File>> {
        if self.writer.is_none() {
            use rustix::fs::{CWD, Mode, OFlags, fchmod, openat};
            // What is on the screen is the user's alone.
            let mode = Mode::from_raw_mode(0o600);
            let fd = openat(
                CWD,
                &self.path,
                OFlags::WRONLY
                    | OFlags::CREATE
                    | OFlags::TRUNC
                    | OFlags::NOFOLLOW
                    | OFlags::NONBLOCK
                    | OFlags::CLOEXEC,
                mode,
            )?;
            let file = File::from(fd);
            if !file.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "recording output path is not a regular file",
                ));
            }
            fchmod(&file, mode)?;
            self.writer = Some(BufWriter::new(file));
        }
        Ok(self.writer.as_mut().expect("writer initialized above"))
    }
}

impl io::Write for LazyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.open()?.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let Some(writer) = &mut self.writer else {
            return Ok(());
        };
        writer.flush()?;
        self.flushed_media = true;
        Ok(())
    }
}

impl PatchWrite for LazyFile {
    fn patch_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let Some(writer) = &mut self.writer else {
            return Ok(());
        };
        io::Write::flush(writer)?;
        std::os::unix::fs::FileExt::write_all_at(writer.get_ref(), bytes, offset)
    }
}

impl Drop for LazyFile {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            drop(writer);
            if !self.flushed_media
                && let Err(error) = std::fs::remove_file(&self.path)
                && error.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!("cannot remove empty {}: {error}", self.path.display());
            }
        }
    }
}

pub(super) fn write_video_samples<W: PatchWrite>(
    mp4: &mut Mp4<W>,
    path: &Path,
    encoded: Vec<(Duration, Encoded)>,
) -> Result<(), RecordError> {
    for (at, encoded) in encoded {
        mp4.add_video(at, encoded.sample, encoded.key)
            .map_err(|error| RecordError::Write {
                path: path.to_owned(),
                error,
            })?;
    }
    Ok(())
}

pub(super) fn write_sound_packets<W: PatchWrite>(
    mp4: &mut Mp4<W>,
    path: &Path,
    clock: &FrameClock,
    pre_origin_audio: &mut PreOriginAudio,
    packets: Vec<sound::Packet>,
) -> Result<(), RecordError> {
    if clock.anchored_origin().is_none() {
        for packet in packets {
            pre_origin_audio.push(packet);
        }
        return Ok(());
    }
    for (at, data) in pre_origin_audio.drain_aligned(clock) {
        mp4.add_audio(at, data, sound::PACKET_SAMPLES as u32)
            .map_err(|error| RecordError::Write {
                path: path.to_owned(),
                error,
            })?;
    }
    for packet in packets {
        if let Some(at) = clock.align_sound(packet.at) {
            mp4.add_audio(at, packet.data, sound::PACKET_SAMPLES as u32)
                .map_err(|error| RecordError::Write {
                    path: path.to_owned(),
                    error,
                })?;
        }
    }
    Ok(())
}

pub(super) fn finalize_recording<W: PatchWrite>(
    loop_result: Result<(), RecordError>,
    finish_encoder: impl FnOnce(&mut Mp4<W>) -> Result<(), RecordError>,
    stop_sound: impl FnOnce(&mut Mp4<W>) -> Result<(), RecordError>,
    mut mp4: Mp4<W>,
    elapsed: Duration,
    path: PathBuf,
) -> Result<W, RecordError> {
    let mut final_err = None;
    if let Err(error) = finish_encoder(&mut mp4) {
        final_err.get_or_insert(error);
    }
    if let Err(error) = stop_sound(&mut mp4) {
        final_err.get_or_insert(error);
    }
    let finished = if loop_result.is_ok() || mp4.has_video() {
        match mp4
            .finish(elapsed)
            .map_err(|error| RecordError::Write { path, error })
        {
            Ok(out) => Some(out),
            Err(error) => {
                final_err.get_or_insert(error);
                None
            }
        }
    } else {
        None
    };
    loop_result?;
    if let Some(error) = final_err {
        return Err(error);
    }
    Ok(finished.expect("mp4 finishes whenever loop_result is Ok"))
}
