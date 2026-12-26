use std::io::Cursor;

use super::*;
use crate::{audio::AudioDecoder, mp4::AudioSample};

const RATE: u32 = 8_000;
/// AAC-LC `AudioSpecificConfig`: 44.1 kHz, mono.
const AAC_LC_MONO: [u8; 2] = [0x12, 0x08];
/// A raw AAC-LC frame holding one channel element without spectral data.
const AAC_SILENT_FRAME: [u8; 4] = [0x01, 0x40, 0x20, 0x07];
/// MPEG-1 Layer III, 128 kbit/s, 44.1 kHz, mono: 417 bytes per frame.
const MP3_HEADER: [u8; 4] = [0xff, 0xfb, 0x90, 0xc0];
const MP3_FRAME_BYTES: usize = 417;

fn ramp(count: usize) -> Vec<i16> {
    (0..count)
        .map(|index| i16::try_from(index * 1000).unwrap() - 8000)
        .collect()
}

fn as_f32(samples: &[i16]) -> Vec<f32> {
    samples
        .iter()
        .map(|&sample| f32::from(sample) / 32768.0)
        .collect()
}

fn assert_samples_eq(decoded: &[f32], expected: &[f32]) {
    assert_eq!(decoded.len(), expected.len());
    for (got, want) in decoded.iter().zip(expected) {
        assert!((got - want).abs() < 1e-6, "{got} != {want}");
    }
}

fn wav(samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&RATE.to_le_bytes());
    fmt.extend_from_slice(&(RATE * 2).to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    let chunk = |id: &[u8], body: &[u8]| {
        [id, &u32::try_from(body.len()).unwrap().to_le_bytes(), body].concat()
    };
    let body = [&b"WAVE"[..], &chunk(b"fmt ", &fmt), &chunk(b"data", &data)].concat();
    chunk(b"RIFF", &body)
}

fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |crc, &byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            if crc & 0x80 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x07
            }
        })
    })
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| {
            if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x8005
            }
        })
    })
}

const FLAC_BLOCK: usize = 16;

fn flac_stream_info(total: usize) -> Vec<u8> {
    let block = u16::try_from(FLAC_BLOCK).unwrap().to_be_bytes();
    let mut info = [block, block].concat();
    info.extend_from_slice(&[0; 6]);
    let packed = (u64::from(RATE) << 44) | (15 << 36) | total as u64;
    info.extend_from_slice(&packed.to_be_bytes());
    info.extend_from_slice(&[0; 16]);
    info
}

/// One mono 16-bit FLAC frame of verbatim samples.
fn flac_frame(number: u8, samples: &[i16]) -> Vec<u8> {
    let mut frame = vec![0xff, 0xf8, 0x60, 0x08, number, (samples.len() - 1) as u8];
    frame.push(crc8(&frame));
    frame.push(0x02);
    frame.extend(samples.iter().flat_map(|sample| sample.to_be_bytes()));
    let crc = crc16(&frame);
    frame.extend_from_slice(&crc.to_be_bytes());
    frame
}

fn flac(samples: &[i16]) -> Vec<u8> {
    let mut file = b"fLaC\x80\x00\x00\x22".to_vec();
    file.extend_from_slice(&flac_stream_info(samples.len()));
    for (number, block) in samples.chunks(FLAC_BLOCK).enumerate() {
        file.extend_from_slice(&flac_frame(u8::try_from(number).unwrap(), block));
    }
    file
}

fn mp3_frame() -> Vec<u8> {
    let mut frame = MP3_HEADER.to_vec();
    frame.resize(MP3_FRAME_BYTES, 0);
    frame
}

fn mp3_frame_with_main_data_begin(offset: u16) -> Vec<u8> {
    let mut frame = mp3_frame();
    let bytes = (offset << 7).to_be_bytes();
    frame[4] = bytes[0];
    frame[5] = bytes[1];
    frame
}

fn adts_frame() -> Vec<u8> {
    [
        &[0xff, 0xf1, 0x50, 0x40, 0x01, 0x7f, 0xfc][..],
        &AAC_SILENT_FRAME,
    ]
    .concat()
}

fn decode_file(bytes: Vec<u8>, extension: &str) -> (AudioFile, Vec<f32>, usize) {
    let mut file = AudioFile::open(Cursor::new(bytes), Some(extension)).expect("opens");
    let mut pcm = Vec::new();
    let mut packets = 0;
    while file.decode_next(&mut pcm).expect("decodes").is_some() {
        packets += 1;
    }
    (file, pcm, packets)
}

fn track(codec: AudioCodec, sample_rate: u32, largest: u32) -> AudioTrack {
    AudioTrack {
        codec,
        sample_rate,
        channels: 1,
        pre_skip: 0,
        timescale: sample_rate,
        samples: vec![AudioSample {
            offset: 0,
            size: largest,
            pts: Duration::ZERO,
            duration: Duration::ZERO,
        }],
        language: None,
        title: None,
    }
}

#[test]
fn wav_file_decodes_to_its_samples_and_seeks() {
    let samples = ramp(17);
    let (mut file, pcm, _) = decode_file(wav(&samples), "wav");
    assert_eq!((file.sample_rate(), file.channels()), (RATE, 1));
    assert_eq!(file.tracks().len(), 1);
    assert_eq!(file.tracks()[0].codec, "pcm_s16le");
    assert_samples_eq(&pcm, &as_f32(&samples));

    let landed = file.seek(Duration::from_millis(1)).expect("seeks");
    assert_eq!(landed, Duration::from_millis(1));
    let mut rest = Vec::new();
    while file.decode_next(&mut rest).expect("decodes").is_some() {}
    assert_samples_eq(&rest, &as_f32(&samples[8..]));
}

#[test]
fn flac_file_decodes_losslessly() {
    let samples = ramp(FLAC_BLOCK * 2);
    let (file, pcm, packets) = decode_file(flac(&samples), "flac");
    assert_eq!(packets, 2);
    assert_eq!(file.duration(), Some(Duration::from_millis(4)));
    assert_samples_eq(&pcm, &as_f32(&samples));
}

#[test]
fn mp3_and_adts_files_decode_whole_frames() {
    let (file, pcm, packets) = decode_file(mp3_frame().repeat(4), "mp3");
    assert_eq!(file.sample_rate(), 44_100);
    assert_eq!(pcm.len(), packets * 1152);
    assert!(packets >= 3, "{packets} MP3 frames");
    assert!(pcm.iter().all(|sample| sample.abs() < 1e-3));

    let (file, pcm, packets) = decode_file(adts_frame().repeat(3), "aac");
    assert_eq!((file.sample_rate(), file.channels()), (44_100, 1));
    assert_eq!((packets, pcm.len()), (3, 3 * 1024));
    assert!(pcm.iter().all(|sample| sample.abs() < 1e-3));
}

#[test]
fn missing_tracks_and_unknown_containers_are_errors() {
    let mut file = AudioFile::open(Cursor::new(wav(&ramp(4))), None).expect("opens");
    assert!(matches!(file.select_track(1), Err(AudioError::NoTrack(1))));
    file.select_track(0).expect("the only track");
    assert!(matches!(
        AudioFile::open(Cursor::new(vec![0u8; 64]), None),
        Err(AudioError::Symphonia(_))
    ));
}

#[test]
fn container_packets_decode_in_pure_rust() {
    let mut aac = AudioDecoder::open(&track(
        AudioCodec::Aac {
            config: AAC_LC_MONO.to_vec(),
        },
        44_100,
        4,
    ))
    .expect("AAC-LC opens");
    let mut pcm = Vec::new();
    aac.decode(&AAC_SILENT_FRAME, &mut pcm)
        .expect("AAC-LC decodes");
    assert_eq!(
        (aac.sample_rate(), aac.channels(), pcm.len()),
        (44_100, 1, 1024)
    );

    let samples = ramp(FLAC_BLOCK);
    let mut flac = AudioDecoder::open(&track(
        AudioCodec::Flac {
            stream_info: flac_stream_info(FLAC_BLOCK),
        },
        RATE,
        64,
    ))
    .expect("FLAC opens");
    pcm.clear();
    flac.decode(&flac_frame(0, &samples), &mut pcm)
        .expect("FLAC decodes");
    assert_samples_eq(&pcm, &as_f32(&samples));

    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let pcm_track = track(
        AudioCodec::Pcm {
            bits: 16,
            float: false,
            big_endian: false,
        },
        RATE,
        u32::try_from(bytes.len()).unwrap(),
    );
    let mut wav_pcm = AudioDecoder::open(&pcm_track).expect("PCM opens");
    pcm.clear();
    wav_pcm.decode(&bytes, &mut pcm).expect("PCM decodes");
    assert_samples_eq(&pcm, &as_f32(&samples));

    let mut mp3 = AudioDecoder::open(&track(AudioCodec::Mp3, 44_100, 417)).expect("MP3 opens");
    pcm.clear();
    mp3.decode(&mp3_frame(), &mut pcm).expect("MP3 decodes");
    assert_eq!(pcm.len(), 1152);
}

#[test]
fn seek_skips_pre_target_packets_in_one_decode_next() {
    let mut bytes = mp3_frame().repeat(3);
    bytes.extend(mp3_frame_with_main_data_begin(500));
    bytes.extend(mp3_frame());

    let mut file = AudioFile::open(Cursor::new(bytes), Some("mp3")).expect("opens");
    let landed = file.seek(Duration::from_millis(80)).expect("seeks");
    assert_eq!(landed, Duration::from_millis(80));

    let mut pcm = Vec::new();
    let first = file.decode_next(&mut pcm).expect("decodes");
    assert_eq!(first, Some(landed));
    assert_eq!(pcm.len(), 1152 - 72);

    let second = file.decode_next(&mut pcm).expect("decodes next");
    assert!(second.is_some());
    assert_eq!(pcm.len(), (1152 - 72) + 1152);
    assert_eq!(file.decode_next(&mut pcm).expect("reaches eof"), None);
}

#[test]
fn seek_past_truncated_target_packet_reaches_eof() {
    let mut bytes = mp3_frame().repeat(3);
    bytes.extend_from_slice(&mp3_frame_with_main_data_begin(500)[..10]);

    let mut file = AudioFile::open(Cursor::new(bytes), Some("mp3")).expect("opens");
    let landed = file.seek(Duration::from_millis(80)).expect("seeks");
    assert_eq!(landed, Duration::from_millis(80));

    let mut pcm = Vec::new();
    assert_eq!(file.decode_next(&mut pcm).expect("reaches eof"), None);
    assert_eq!(pcm, [] as [f32; 0]);
    assert_eq!(file.seek_target, None);
}

#[test]
fn id3v2_prefixed_mp3_probes_and_decodes() {
    let mut bytes = b"ID3\x03\x00\x00\x00\x00\x00\x10".to_vec();
    bytes.extend_from_slice(&[0u8; 16]);
    bytes.extend(mp3_frame().repeat(3));

    let mut file = AudioFile::open(Cursor::new(bytes), None).expect("probes past ID3v2");
    let mut pcm = Vec::new();
    let mut packets = 0;
    while file.decode_next(&mut pcm).expect("decodes").is_some() {
        packets += 1;
    }
    assert_eq!(file.sample_rate(), 44_100);
    assert!(packets >= 2, "{packets} MP3 frames");
}

#[test]
fn time_to_duration_clamps_negative_times_to_zero() {
    let subsecond_negative = Time::try_new(-1, 500_000_000).expect("valid nanos");
    assert_eq!(time_to_duration(subsecond_negative), Duration::ZERO);

    let whole_negative = Time::try_new(-2, 0).expect("valid nanos");
    assert_eq!(time_to_duration(whole_negative), Duration::ZERO);

    assert_eq!(time_to_duration(Time::ZERO), Duration::ZERO);

    let positive = Time::try_new(2, 250_000_000).expect("valid nanos");
    assert_eq!(time_to_duration(positive), Duration::new(2, 250_000_000));
}

#[test]
fn pcm_codec_parameters_handles_empty_sample_table() {
    let samples = ramp(16);
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let pcm_track = AudioTrack {
        codec: AudioCodec::Pcm {
            bits: 16,
            float: false,
            big_endian: false,
        },
        sample_rate: RATE,
        channels: 1,
        pre_skip: 0,
        timescale: RATE,
        samples: Vec::new(),
        language: None,
        title: None,
    };
    let params = codec_parameters(&pcm_track).expect("streaming PCM track must open");
    assert!(params.max_frames_per_packet.is_some_and(|n| n > 0));
    let mut decoder = PacketDecoder::open(&pcm_track).expect("streaming PCM decoder opens");
    let mut out = Vec::new();
    decoder
        .decode(&bytes, &mut out)
        .expect("streaming PCM decodes");
    assert_samples_eq(&out, &as_f32(&samples));
}

#[test]
fn select_track_clears_pending_seek_target() {
    let mut file = AudioFile::open(Cursor::new(wav(&ramp(16))), Some("wav")).expect("opens");
    file.seek(Duration::from_millis(1)).expect("seeks");
    assert!(file.seek_target.is_some());
    file.select_track(0).expect("select track");
    assert_eq!(
        file.seek_target, None,
        "select_track must clear stale seek_target"
    );
}
