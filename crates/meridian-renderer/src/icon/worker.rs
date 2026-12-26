use std::{
    fs::File,
    io::{self, Read as _},
    os::unix::fs::MetadataExt as _,
    path::Path,
    sync::{PoisonError, atomic::Ordering, mpsc},
};

use meridian_icons::IconTheme;
use rustix::fs::{Mode, OFlags, openat};
use tracing::warn;

use crate::svg;

use super::{
    Drawing, Drawn, FileStamp, JobRequest, Outcome, Picture, Revalidate, Source, Wake, Wanted,
    raster::drawn_bytes, watch,
};

const NICE: i32 = 10;
// Caps user-editable icon file reads so oversized SVGs or rasters cannot exhaust memory.
const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;

fn read_icon_file(path: &Path) -> io::Result<Vec<u8>> {
    let fd = openat(
        rustix::fs::CWD,
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let file = File::from(fd);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "icon path is not a regular file",
        ));
    }
    if metadata.len() > MAX_ICON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("icon exceeds {MAX_ICON_BYTES} byte limit"),
        ));
    }
    let capacity = usize::try_from(metadata.len()).unwrap_or(0).min(64 * 1024);
    let mut data = Vec::with_capacity(capacity);
    file.take(MAX_ICON_BYTES.saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_ICON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("icon exceeds {MAX_ICON_BYTES} byte limit"),
        ));
    }
    Ok(data)
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

fn content_hash(data: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(super) fn next_job(wanted: &Wanted) -> Option<JobRequest> {
    let mut asked = wanted.asked.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if asked.closed {
            return None;
        }
        if let Some(key) = asked.sizes.keys().next().cloned()
            && let Some(drawing) = asked.sizes.remove(&key)
        {
            return Some(JobRequest {
                theme: key.0,
                key: (key.1, drawing),
                accent: asked.accent,
                previous: None,
            });
        }
        if let Some(key) = asked.revalidate.keys().next().cloned()
            && let Some(previous) = asked.revalidate.remove(&key)
        {
            asked.revalidating_in_flight += 1;
            return Some(JobRequest {
                theme: key.0,
                key: key.1,
                accent: asked.accent,
                previous: Some(previous),
            });
        }
        asked = wanted
            .changed
            .wait(asked)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn previous_file(
    previous: Option<&Revalidate>,
) -> Option<(&Path, bool, &Option<FileStamp>, usize, u64)> {
    match previous.filter(|prev| prev.has_icon)?.source.as_ref()? {
        Source::File {
            path,
            symbolic,
            stamp,
            content_len,
            content_hash,
        } => Some((
            path.as_path(),
            *symbolic,
            stamp,
            *content_len,
            *content_hash,
        )),
        Source::Widget | Source::FallbackWidget => None,
    }
}

pub(super) fn resolve_file(
    file: &Path,
    symbolic: bool,
    drawing: Drawing,
    accent: u32,
    previous: Option<&Revalidate>,
) -> Option<(Outcome, Option<u32>)> {
    let stamp = file_stamp(file);
    let had_icon = previous.is_some_and(|prev| prev.has_icon);
    let prev_file = previous_file(previous);
    if let Some((prev_path, prev_sym, prev_stamp, _, _)) = prev_file
        && prev_path == file
        && prev_sym == symbolic
        && stamp.is_some()
        && *prev_stamp == stamp
    {
        let source = previous.and_then(|prev| prev.source.clone());
        return Some((Outcome::Unchanged { source }, None));
    }
    let data = match read_icon_file(file) {
        Ok(data) => data,
        Err(error) => {
            warn!("icon {}: {error}", file.display());
            return had_icon.then_some((Outcome::KeepPrevious, None));
        }
    };
    let hash = content_hash(&data);
    let source = Some(Source::File {
        path: file.to_path_buf(),
        symbolic,
        stamp,
        content_len: data.len(),
        content_hash: hash,
    });
    if let Some((_, prev_sym, _, prev_len, prev_hash)) = prev_file
        && prev_sym == symbolic
        && prev_len == data.len()
        && prev_hash == hash
    {
        return Some((Outcome::Unchanged { source }, None));
    }
    match drawn_bytes(file, &data, drawing.pixels, symbolic, accent) {
        Ok((picture, accented)) => Some((
            Outcome::Loaded {
                picture,
                symbolic,
                source,
            },
            accented.then_some(accent),
        )),
        Err(error) => {
            warn!("icon {}: {error}", file.display());
            had_icon.then_some((Outcome::KeepPrevious, None))
        }
    }
}

fn resolve_icon(
    icons: &IconTheme,
    names: &[String],
    drawing: Drawing,
    accent: u32,
    previous: Option<&Revalidate>,
) -> (Outcome, Option<u32>) {
    let widget = names
        .iter()
        .enumerate()
        .find_map(|(index, name)| Some((index, meridian_icons::drawn::strokes(name)?)));
    let search = widget.map_or(names, |(index, _)| &names[..index]);
    if let Some((name, file)) = icons.find_first(search, drawing.size(), drawing.scale) {
        let symbolic = name.ends_with("-symbolic");
        if let Some(resolved) = resolve_file(&file, symbolic, drawing, accent, previous) {
            return resolved;
        }
    }
    if let Some((_, strokes)) = widget {
        if previous.is_some_and(|prev| prev.has_icon && prev.source == Some(Source::FallbackWidget))
        {
            return (
                Outcome::Unchanged {
                    source: Some(Source::FallbackWidget),
                },
                None,
            );
        }
        if let Some(painted) = svg::stroked(
            strokes,
            drawing.pixels,
            meridian_icons::drawn::width(drawing.size()),
        ) {
            return (
                Outcome::Loaded {
                    picture: Picture::Painted(painted),
                    symbolic: true,
                    source: Some(Source::FallbackWidget),
                },
                None,
            );
        }
    }
    if previous.is_some_and(|prev| !prev.has_icon) {
        (Outcome::Unchanged { source: None }, None)
    } else {
        (Outcome::Missing, None)
    }
}

pub(super) fn notify_wake(wanted: &Wanted, wake: Option<&Wake>) {
    let Some(wake) = wake else {
        return;
    };
    if !wanted.wake_pending.swap(true, Ordering::SeqCst) {
        wake();
    }
}

pub(super) fn deliver_drawn(
    wanted: &Wanted,
    sender: &mpsc::Sender<Drawn>,
    wake: Option<&Wake>,
    drawn: Drawn,
    is_revalidation: bool,
) -> bool {
    let changed = matches!(drawn.outcome, Outcome::Loaded { .. } | Outcome::Missing);
    let sent = sender.send(drawn).is_ok();
    let batch_done = if is_revalidation {
        let mut asked = wanted.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.revalidating_in_flight = asked.revalidating_in_flight.saturating_sub(1);
        asked.revalidate.is_empty() && asked.revalidating_in_flight == 0
    } else {
        true
    };
    if !sent {
        return false;
    }
    if changed || batch_done {
        notify_wake(wanted, wake);
    }
    true
}

pub(super) fn draw_wanted(wanted: &Wanted, sender: &mpsc::Sender<Drawn>, wake: Option<&Wake>) {
    // Below what is on screen, which a burst of icons on every core would
    // otherwise hold up, though never left without a share, as a canvas
    // may wait to show until they are drawn.
    if let Err(error) = rustix::process::setpriority_process(None, NICE) {
        warn!("an icon thread keeps its priority: {error}");
    }
    while let Some(job) = next_job(wanted) {
        let icons = if watch::active() {
            IconTheme::cached_trusted(&job.theme)
        } else {
            IconTheme::cached(&job.theme)
        };
        watch::follow(&job.theme, &icons, wake);
        let revision = icons.loaded_revision();
        let is_revalidation = job.previous.is_some();
        let (outcome, accent) = resolve_icon(
            &icons,
            &job.key.0,
            job.key.1,
            job.accent,
            job.previous.as_ref(),
        );
        let drawn = Drawn {
            outcome,
            accent,
            theme: job.theme,
            revision,
            key: job.key,
        };
        if !deliver_drawn(wanted, sender, wake, drawn, is_revalidation) {
            return;
        }
    }
}
