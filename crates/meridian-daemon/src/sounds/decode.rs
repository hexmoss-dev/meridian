use std::{
    collections::{HashMap, HashSet},
    fs::{File, OpenOptions},
    io::{Cursor, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

use pipewire::spa::sys as spa_sys;

use super::{Clip, Resolved};

pub(super) const FALLBACK_THEME: &str = "freedesktop";
pub(super) const INDEX: &str = "index.theme";
const EXTENSIONS: [&str; 3] = ["oga", "ogg", "wav"];
/// How much of a file is played at most: a notification may name any
/// file, and decoding it holds the daemon up.
pub(super) const LONGEST_SECONDS: usize = 10;
/// The most samples kept of a file, as many as ten seconds of 192 kHz
/// stereo: its rate and channels are the header's own words, which may
/// say anything.
pub(super) const MAX_SAMPLES: usize = 192_000 * 2 * LONGEST_SECONDS;
// Matches POSIX NAME_MAX so theme and sound names stay single path entries.
const MAX_NAME_BYTES: usize = 255;
// Bounds theme inheritance chains against loops or wide fan-out.
const MAX_THEMES: usize = 64;
// Bounds index.theme reads so an oversized file cannot exhaust memory.
const MAX_INDEX_BYTES: usize = 64 * 1024;
// Bounds acceptable PCM/Vorbis sample rates before building a PipeWire stream.
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 384_000;
// Caps sound files read into memory for decoding (covers 10s of uncompressed 192 kHz stereo).
const MAX_DECODE_FILE_BYTES: u64 = 16 * 1024 * 1024;

const CHANNEL_SOUNDS: [(u32, &[&str]); 9] = [
    (spa_sys::SPA_AUDIO_CHANNEL_FL, &["audio-channel-front-left"]),
    (
        spa_sys::SPA_AUDIO_CHANNEL_FR,
        &["audio-channel-front-right"],
    ),
    (
        spa_sys::SPA_AUDIO_CHANNEL_FC,
        &["audio-channel-front-center"],
    ),
    (
        spa_sys::SPA_AUDIO_CHANNEL_LFE,
        &["audio-channel-lfe", "audio-channel-front-center"],
    ),
    (spa_sys::SPA_AUDIO_CHANNEL_RL, &["audio-channel-rear-left"]),
    (spa_sys::SPA_AUDIO_CHANNEL_RR, &["audio-channel-rear-right"]),
    (
        spa_sys::SPA_AUDIO_CHANNEL_RC,
        &["audio-channel-rear-center"],
    ),
    (spa_sys::SPA_AUDIO_CHANNEL_SL, &["audio-channel-side-left"]),
    (spa_sys::SPA_AUDIO_CHANNEL_SR, &["audio-channel-side-right"]),
];

pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
}

pub fn channel_names(position: u32) -> Option<&'static [&'static str]> {
    CHANNEL_SOUNDS
        .iter()
        .find(|(known, _)| *known == position)
        .map(|&(_, names)| names)
}

pub fn bases() -> Vec<PathBuf> {
    meridian_dirs::data_folders()
        .into_iter()
        .map(|folder| folder.join("sounds"))
        .collect()
}

pub fn resolve(
    bases: &[PathBuf],
    theme: &str,
    names: &[String],
    cached: &HashMap<PathBuf, Option<SystemTime>>,
) -> Option<Resolved> {
    let file = names.iter().find_map(|name| find(bases, theme, name));
    let Some(file) = file else {
        tracing::debug!("no sound {names:?} in the theme {theme}");
        return None;
    };
    let changed = std::fs::metadata(&file)
        .and_then(|metadata| metadata.modified())
        .ok();
    if cached.get(&file) == Some(&changed) {
        return Some(Resolved::Cached(file, changed));
    }
    let clip = decode(&file)?;
    Some(Resolved::Decoded(file, changed, clip))
}

pub(super) fn read_index(path: &Path) -> Option<String> {
    let fd = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NONBLOCK,
        rustix::fs::Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    let metadata = file.metadata().ok()?;
    let limit = MAX_INDEX_BYTES as u64;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    (text.len() <= MAX_INDEX_BYTES).then_some(text)
}

fn inherits(index: &str) -> Vec<String> {
    let mut in_theme = false;
    for line in index.lines().map(str::trim) {
        if line.starts_with('[') {
            in_theme = line == "[Sound Theme]";
        } else if in_theme
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "Inherits"
        {
            return value
                .split(',')
                .map(|parent| parent.trim().to_owned())
                .collect();
        }
    }
    Vec::new()
}

pub(super) fn themes(bases: &[PathBuf], theme: &str) -> Vec<String> {
    let mut themes = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting = vec![theme.to_owned()];
    while let Some(theme) = waiting.pop() {
        if !is_valid_name(&theme) || !seen.insert(theme.clone()) {
            continue;
        }
        if themes.len() >= MAX_THEMES {
            break;
        }
        let index = bases
            .iter()
            .map(|base| base.join(&theme).join(INDEX))
            .find(|index| index.is_file());
        if let Some(index) = index.and_then(|index| read_index(&index)) {
            // Looked in in the order listed.
            waiting.extend(inherits(&index).into_iter().rev());
        }
        themes.push(theme);
    }
    if !themes.iter().any(|theme| theme == FALLBACK_THEME) {
        themes.push(FALLBACK_THEME.to_owned());
    }
    themes
}

pub(super) fn find(bases: &[PathBuf], theme: &str, name: &str) -> Option<PathBuf> {
    if !is_valid_name(name) {
        return None;
    }
    let themes = themes(bases, theme);
    let mut name = name;
    loop {
        if !is_valid_name(name) {
            return None;
        }
        let found = themes.iter().find_map(|theme| {
            bases.iter().find_map(|base| {
                EXTENSIONS
                    .iter()
                    .map(|extension| {
                        base.join(theme)
                            .join("stereo")
                            .join(format!("{name}.{extension}"))
                    })
                    .find(|file| file.is_file())
            })
        });
        if found.is_some() {
            return found;
        }
        name = &name[..name.rfind('-')?];
    }
}

/// The sound in `file`, Ogg Vorbis or WAV, its first two channels at most.
/// Anything but a file is refused, a pipe or a device never ending.
pub fn decode(file: &Path) -> Option<Clip> {
    let opened = match OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(file)
    {
        Ok(opened) => opened,
        Err(error) => {
            tracing::warn!("cannot play {}: {error}", file.display());
            return None;
        }
    };
    let metadata = match opened.metadata() {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => {
            tracing::warn!("cannot play {}: not a file", file.display());
            return None;
        }
    };
    if metadata.len() > MAX_DECODE_FILE_BYTES {
        tracing::warn!(
            "cannot play {}: exceeds {} byte limit",
            file.display(),
            MAX_DECODE_FILE_BYTES
        );
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    if let Err(error) = opened
        .take(MAX_DECODE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
    {
        tracing::warn!("cannot play {}: {error}", file.display());
        return None;
    }
    if bytes.len() as u64 > MAX_DECODE_FILE_BYTES {
        tracing::warn!(
            "cannot play {}: exceeds {} byte limit",
            file.display(),
            MAX_DECODE_FILE_BYTES
        );
        return None;
    }
    let decoded = if file.extension().is_some_and(|extension| extension == "wav") {
        decode_wav(bytes)
    } else {
        decode_vorbis(bytes)
    };
    match decoded {
        Ok(clip)
            if (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&clip.rate)
                && clip.channels > 0
                && !clip.samples.is_empty() =>
        {
            Some(clip)
        }
        Ok(_) => {
            tracing::warn!("{} holds no sound", file.display());
            None
        }
        Err(error) => {
            tracing::warn!("cannot play {}: {error}", file.display());
            None
        }
    }
}

fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn decode_vorbis(bytes: Vec<u8>) -> Result<Clip, Box<dyn std::error::Error>> {
    let mut reader = lewton::inside_ogg::OggStreamReader::new(Cursor::new(bytes))?;
    let rate = reader.ident_hdr.audio_sample_rate;
    let channels = usize::from(reader.ident_hdr.audio_channels);
    let most = most_samples(rate, channels);
    let mut samples = Vec::new();
    while samples.len() < most
        && let Some(packet) =
            reader.read_dec_packet_generic::<lewton::samples::InterleavedSamples<f32>>()?
    {
        samples.extend(packet.samples.into_iter().map(sanitize_sample));
    }
    samples.truncate(most);
    Ok(two_channels(rate, channels, samples))
}

fn decode_wav(bytes: Vec<u8>) -> Result<Clip, Box<dyn std::error::Error>> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    let most = most_samples(spec.sample_rate, channels);
    let samples = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .take(most)
            .map(|sample| sample.map(sanitize_sample))
            .collect::<Result<Vec<_>, _>>()?,
        hound::SampleFormat::Int => {
            // The header's own word, which may say anything.
            let bits = spec.bits_per_sample;
            if !(1..=32).contains(&bits) {
                return Err(format!("{bits} bits a sample").into());
            }
            let full = (1_i64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .take(most)
                .map(|sample| sample.map(|sample| sanitize_sample(sample as f32 / full)))
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    Ok(two_channels(spec.sample_rate, channels, samples))
}

pub(super) fn most_samples(rate: u32, channels: usize) -> usize {
    (rate as usize)
        .saturating_mul(channels)
        .saturating_mul(LONGEST_SECONDS)
        .min(MAX_SAMPLES)
}

pub(super) fn two_channels(rate: u32, channels: usize, mut samples: Vec<f32>) -> Clip {
    if channels <= 2 {
        samples.truncate(samples.len() / channels.max(1) * channels);
        return Clip {
            rate,
            channels,
            samples,
        };
    }
    Clip {
        rate,
        channels: 2,
        samples: samples
            .chunks_exact(channels)
            .flat_map(|frame| [frame[0], frame[1]])
            .collect(),
    }
}
