use std::io::Cursor;

use super::*;

fn box_of(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let size = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    out
}

fn full_box(kind: [u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(4 + body.len());
    inner.push(version);
    inner.push(((flags >> 16) & 0xff) as u8);
    inner.push(((flags >> 8) & 0xff) as u8);
    inner.push((flags & 0xff) as u8);
    inner.extend_from_slice(body);
    box_of(kind, &inner)
}

fn tkhd_with_matrix(track_id: u32, matrix: [i32; 9], width: u32, height: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&track_id.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&[0u8; 16]);
    for entry in matrix {
        body.extend_from_slice(&entry.to_be_bytes());
    }
    body.extend_from_slice(&(width << 16).to_be_bytes());
    body.extend_from_slice(&(height << 16).to_be_bytes());
    full_box(*b"tkhd", 0, 3, &body)
}

fn build_standard_mp4(matrix: [i32; 9]) -> Vec<u8> {
    let ftyp = box_of(*b"ftyp", b"isom\0\0\x02\0isommp41");
    let sps = [0x67, 0x42, 0xc0, 0x1e, 0xd9];
    let pps = [0x68, 0xce, 0x38, 0x80];
    let mut avc_cfg = vec![1, 0x42, 0xc0, 0x1e, 0xff, 0xe1];
    avc_cfg.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avc_cfg.extend_from_slice(&sps);
    avc_cfg.push(1);
    avc_cfg.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avc_cfg.extend_from_slice(&pps);
    let avc_cfg_box = box_of(*b"avcC", &avc_cfg);

    let mut visual_entry = vec![0u8; 24];
    visual_entry.extend_from_slice(&1280u16.to_be_bytes());
    visual_entry.extend_from_slice(&720u16.to_be_bytes());
    visual_entry.extend_from_slice(&[0u8; 50]);
    visual_entry.extend_from_slice(&avc_cfg_box);
    let visual_box = box_of(*b"avc1", &visual_entry);

    let mut stsd_body = Vec::new();
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&visual_box);
    let sample_desc = full_box(*b"stsd", 0, 0, &stsd_body);

    // Two video samples: 1 keyframe + 1 P-frame, 3000 ticks each at 90 kHz.
    let sample0 = [0, 0, 0, 3, 0x65, 0xaa, 0xbb];
    let sample1 = [0, 0, 0, 2, 0x41, 0xcc];
    let mut mdat_body = Vec::new();
    mdat_body.extend_from_slice(&sample0);
    mdat_body.extend_from_slice(&sample1);
    let mdat = box_of(*b"mdat", &mdat_body);
    let sample_offset = (ftyp.len() + 8) as u32;

    let mut time_table = Vec::new();
    time_table.extend_from_slice(&1u32.to_be_bytes());
    time_table.extend_from_slice(&2u32.to_be_bytes());
    time_table.extend_from_slice(&3000u32.to_be_bytes());
    let time_box = full_box(*b"stts", 0, 0, &time_table);

    let mut sync_table = Vec::new();
    sync_table.extend_from_slice(&1u32.to_be_bytes());
    sync_table.extend_from_slice(&1u32.to_be_bytes());
    let sync_box = full_box(*b"stss", 0, 0, &sync_table);

    let mut chunk_map = Vec::new();
    chunk_map.extend_from_slice(&1u32.to_be_bytes());
    chunk_map.extend_from_slice(&1u32.to_be_bytes());
    chunk_map.extend_from_slice(&2u32.to_be_bytes());
    chunk_map.extend_from_slice(&1u32.to_be_bytes());
    let chunk_map_box = full_box(*b"stsc", 0, 0, &chunk_map);

    let mut size_table = Vec::new();
    size_table.extend_from_slice(&0u32.to_be_bytes());
    size_table.extend_from_slice(&2u32.to_be_bytes());
    size_table.extend_from_slice(&(sample0.len() as u32).to_be_bytes());
    size_table.extend_from_slice(&(sample1.len() as u32).to_be_bytes());
    let size_box = full_box(*b"stsz", 0, 0, &size_table);

    let mut offset_table = Vec::new();
    offset_table.extend_from_slice(&1u32.to_be_bytes());
    offset_table.extend_from_slice(&sample_offset.to_be_bytes());
    let offset_box = full_box(*b"stco", 0, 0, &offset_table);

    let stbl = box_of(
        *b"stbl",
        &[
            sample_desc,
            time_box,
            sync_box,
            chunk_map_box,
            size_box,
            offset_box,
        ]
        .concat(),
    );
    let minf = box_of(*b"minf", &stbl);
    let mut mdhd = Vec::new();
    mdhd.extend_from_slice(&[0u8; 8]);
    mdhd.extend_from_slice(&90_000u32.to_be_bytes());
    mdhd.extend_from_slice(&6000u32.to_be_bytes());
    mdhd.extend_from_slice(&[0u8; 4]);
    let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"vide");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
    let tkhd = tkhd_with_matrix(1, matrix, 1280, 720);
    let trak = box_of(*b"trak", &[tkhd, mdia].concat());

    // Add AAC audio track with esds ASC [0x11, 0x90] (48 kHz stereo AAC-LC).
    let audio_trak = build_aac_track(sample_offset, 0);
    let moov = box_of(*b"moov", &[trak, audio_trak].concat());
    [ftyp, mdat, moov].concat()
}

fn build_aac_track(offset: u32, sample_size: u32) -> Vec<u8> {
    build_labeled_aac_track(offset, sample_size, &AacLabels::default())
}

#[derive(Default)]
struct AacLabels<'a> {
    track_id: u32,
    packed_language: u16,
    extended_language: Option<&'a str>,
    name: Option<&'a str>,
}

fn build_labeled_aac_track(offset: u32, sample_size: u32, labels: &AacLabels<'_>) -> Vec<u8> {
    let asc = [0x11u8, 0x90];
    let dsi = [0x05, asc.len() as u8, asc[0], asc[1]];
    let mut dec_cfg = vec![0x04, (13 + dsi.len()) as u8, 0x40, 0x15];
    dec_cfg.extend_from_slice(&[0u8; 11]);
    dec_cfg.extend_from_slice(&dsi);
    let mut es_desc = vec![0x03, (3 + dec_cfg.len()) as u8, 0, 2, 0];
    es_desc.extend_from_slice(&dec_cfg);
    let esds = full_box(*b"esds", 0, 0, &es_desc);

    let mut mp4a = vec![0u8; 16];
    mp4a.extend_from_slice(&2u16.to_be_bytes());
    mp4a.extend_from_slice(&16u16.to_be_bytes());
    mp4a.extend_from_slice(&0u32.to_be_bytes());
    mp4a.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
    mp4a.extend_from_slice(&esds);
    let mp4a_box = box_of(*b"mp4a", &mp4a);

    let mut stsd_body = Vec::new();
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&mp4a_box);
    let sample_desc = full_box(*b"stsd", 0, 0, &stsd_body);

    let time_box = full_box(*b"stts", 0, 0, &0u32.to_be_bytes());
    let chunk_map = full_box(*b"stsc", 0, 0, &0u32.to_be_bytes());
    let mut size_table = Vec::new();
    size_table.extend_from_slice(&sample_size.to_be_bytes());
    size_table.extend_from_slice(&0u32.to_be_bytes());
    let size_box = full_box(*b"stsz", 0, 0, &size_table);
    let offset_box = full_box(
        *b"stco",
        0,
        0,
        &[0u32.to_be_bytes(), offset.to_be_bytes()].concat()[..4],
    );
    let stbl = box_of(
        *b"stbl",
        &[sample_desc, time_box, chunk_map, size_box, offset_box].concat(),
    );
    let minf = box_of(*b"minf", &stbl);
    let mut mdhd = vec![0u8; 8];
    mdhd.extend_from_slice(&48_000u32.to_be_bytes());
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&labels.packed_language.to_be_bytes());
    mdhd.extend_from_slice(&[0u8; 2]);
    let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
    let elng = labels.extended_language.map_or_else(Vec::new, |tag| {
        full_box(*b"elng", 0, 0, &[tag.as_bytes(), b"\0"].concat())
    });
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let mdia = box_of(*b"mdia", &[mdhd, elng, hdlr, minf].concat());
    let tkhd = tkhd_with_matrix(
        labels.track_id.max(2),
        [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000],
        0,
        0,
    );
    let udta = labels.name.map_or_else(Vec::new, |name| {
        box_of(*b"udta", &box_of(*b"name", name.as_bytes()))
    });
    box_of(*b"trak", &[tkhd, mdia, udta].concat())
}

fn build_fragmented_moov() -> Vec<u8> {
    let mut dops = vec![0u8, 2];
    dops.extend_from_slice(&312u16.to_be_bytes());
    dops.extend_from_slice(&48_000u32.to_be_bytes());
    dops.extend_from_slice(&0i16.to_be_bytes());
    dops.push(0);
    let dops_box = box_of(*b"dOps", &dops);
    let mut opus_entry = vec![0u8; 16];
    opus_entry.extend_from_slice(&2u16.to_be_bytes());
    opus_entry.extend_from_slice(&16u16.to_be_bytes());
    opus_entry.extend_from_slice(&0u32.to_be_bytes());
    opus_entry.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
    opus_entry.extend_from_slice(&dops_box);
    let opus_box = box_of(*b"Opus", &opus_entry);
    let stsd = full_box(
        *b"stsd",
        0,
        0,
        &[1u32.to_be_bytes().as_slice(), &opus_box].concat(),
    );
    let minf = box_of(*b"minf", &box_of(*b"stbl", &stsd));
    let mut mdhd = vec![0u8; 8];
    mdhd.extend_from_slice(&48_000u32.to_be_bytes());
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&[0u8; 4]);
    let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let audio_trak = box_of(
        *b"trak",
        &[
            tkhd_with_matrix(2, identity, 0, 0),
            box_of(*b"mdia", &[mdhd, hdlr, minf].concat()),
        ]
        .concat(),
    );

    let mut hevc_cfg = vec![0u8; 21];
    hevc_cfg.push(0x03);
    hevc_cfg.push(1);
    hevc_cfg.push(0x80 | 0x21);
    hevc_cfg.extend_from_slice(&1u16.to_be_bytes());
    hevc_cfg.extend_from_slice(&2u16.to_be_bytes());
    hevc_cfg.extend_from_slice(&[0x42, 0x01]);
    let hevc_cfg_box = box_of(*b"hvcC", &hevc_cfg);
    let mut visual_entry = vec![0u8; 24];
    visual_entry.extend_from_slice(&640u16.to_be_bytes());
    visual_entry.extend_from_slice(&480u16.to_be_bytes());
    visual_entry.extend_from_slice(&[0u8; 50]);
    visual_entry.extend_from_slice(&hevc_cfg_box);
    let visual_box = box_of(*b"hvc1", &visual_entry);
    let v_stsd = full_box(
        *b"stsd",
        0,
        0,
        &[1u32.to_be_bytes().as_slice(), &visual_box].concat(),
    );
    let v_minf = box_of(*b"minf", &box_of(*b"stbl", &v_stsd));
    let mut v_mdhd = vec![0u8; 8];
    v_mdhd.extend_from_slice(&90_000u32.to_be_bytes());
    v_mdhd.extend_from_slice(&0u32.to_be_bytes());
    v_mdhd.extend_from_slice(&[0u8; 4]);
    let v_mdhd = full_box(*b"mdhd", 0, 0, &v_mdhd);
    let mut v_hdlr = vec![0u8; 4];
    v_hdlr.extend_from_slice(b"vide");
    v_hdlr.extend_from_slice(&[0u8; 12]);
    let v_hdlr = full_box(*b"hdlr", 0, 0, &v_hdlr);
    let video_trak = box_of(
        *b"trak",
        &[
            tkhd_with_matrix(1, identity, 640, 480),
            box_of(*b"mdia", &[v_mdhd, v_hdlr, v_minf].concat()),
        ]
        .concat(),
    );
    box_of(*b"moov", &[video_trak, audio_trak].concat())
}

pub(crate) fn build_fragmented_mp4(v_sample: &[u8], a_sample: &[u8]) -> Vec<u8> {
    let ftyp = box_of(*b"ftyp", b"iso5\0\0\x02\0iso5");
    let moov = build_fragmented_moov();
    let mdat = box_of(*b"mdat", &[v_sample, a_sample].concat());

    let build_moof = |v_data_off: i32, a_data_off: i32| {
        let v_tfhd = full_box(*b"tfhd", 0, 0x02_0000, &1u32.to_be_bytes());
        let v_tfdt = full_box(*b"tfdt", 1, 0, &0u64.to_be_bytes());
        let mut v_trun = Vec::new();
        v_trun.extend_from_slice(&1u32.to_be_bytes());
        v_trun.extend_from_slice(&v_data_off.to_be_bytes());
        v_trun.extend_from_slice(&3000u32.to_be_bytes());
        v_trun.extend_from_slice(&(v_sample.len() as u32).to_be_bytes());
        v_trun.extend_from_slice(&0x0200_0000u32.to_be_bytes());
        let v_trun = full_box(*b"trun", 0, 0x000701, &v_trun);
        let v_traf = box_of(*b"traf", &[v_tfhd, v_tfdt, v_trun].concat());

        let a_tfhd = full_box(*b"tfhd", 0, 0x02_0000, &2u32.to_be_bytes());
        let a_tfdt = full_box(*b"tfdt", 1, 0, &0u64.to_be_bytes());
        let mut a_trun = Vec::new();
        a_trun.extend_from_slice(&1u32.to_be_bytes());
        a_trun.extend_from_slice(&a_data_off.to_be_bytes());
        a_trun.extend_from_slice(&960u32.to_be_bytes());
        a_trun.extend_from_slice(&(a_sample.len() as u32).to_be_bytes());
        let a_trun = full_box(*b"trun", 0, 0x000301, &a_trun);
        let a_traf = box_of(*b"traf", &[a_tfhd, a_tfdt, a_trun].concat());
        box_of(*b"moof", &[v_traf, a_traf].concat())
    };
    let moof_len = i32::try_from(build_moof(0, 0).len()).unwrap();
    let v_len = i32::try_from(v_sample.len()).unwrap();
    let fragment = build_moof(moof_len + 8, moof_len + 8 + v_len);
    [ftyp, moov, fragment, mdat].concat()
}

pub(crate) fn split_at_moof(bytes: &[u8]) -> (&[u8], &[u8]) {
    let moof = bytes
        .windows(4)
        .position(|kind| kind == b"moof")
        .expect("a moof box")
        - 4;
    bytes.split_at(moof)
}

fn build_uniform_stsz_video_track(track_id: u32, uniform_size: u32, sample_count: u32) -> Vec<u8> {
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let mut avc_cfg = vec![1, 0x64, 0, 0x1f, 0xff, 0xe1];
    avc_cfg.extend_from_slice(&2u16.to_be_bytes());
    avc_cfg.extend_from_slice(&[0x67, 0x64]);
    avc_cfg.push(1);
    avc_cfg.extend_from_slice(&2u16.to_be_bytes());
    avc_cfg.extend_from_slice(&[0x68, 0xeb]);
    let mut visual = vec![0u8; 24];
    visual.extend_from_slice(&640u16.to_be_bytes());
    visual.extend_from_slice(&480u16.to_be_bytes());
    visual.extend_from_slice(&[0u8; 50]);
    visual.extend_from_slice(&box_of(*b"avcC", &avc_cfg));
    let sample_desc = full_box(
        *b"stsd",
        0,
        0,
        &[1u32.to_be_bytes().as_slice(), &box_of(*b"avc1", &visual)].concat(),
    );
    let chunk_map = full_box(
        *b"stsc",
        0,
        0,
        &[
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            sample_count.to_be_bytes(),
            1u32.to_be_bytes(),
        ]
        .concat(),
    );
    let size_box = full_box(
        *b"stsz",
        0,
        0,
        &[uniform_size.to_be_bytes(), sample_count.to_be_bytes()].concat(),
    );
    let offset_box = full_box(
        *b"stco",
        0,
        0,
        &[1u32.to_be_bytes(), 0u32.to_be_bytes()].concat(),
    );
    let stbl = box_of(
        *b"stbl",
        &[sample_desc, chunk_map, size_box, offset_box].concat(),
    );
    let minf = box_of(*b"minf", &stbl);
    let mut mdhd = vec![0u8; 8];
    mdhd.extend_from_slice(&90_000u32.to_be_bytes());
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&[0u8; 4]);
    let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"vide");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
    box_of(
        *b"trak",
        &[tkhd_with_matrix(track_id, identity, 640, 480), mdia].concat(),
    )
}

fn build_non_nal_video_mp4(fourcc: [u8; 4], sample_payload: &[u8]) -> Vec<u8> {
    let ftyp = box_of(*b"ftyp", b"isom\0\0\x02\0isommp41");
    let mut visual_entry = vec![0u8; 24];
    visual_entry.extend_from_slice(&1920u16.to_be_bytes());
    visual_entry.extend_from_slice(&1080u16.to_be_bytes());
    visual_entry.extend_from_slice(&[0u8; 50]);
    let visual_box = box_of(fourcc, &visual_entry);

    let mut stsd_body = Vec::new();
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&visual_box);
    let sample_desc = full_box(*b"stsd", 0, 0, &stsd_body);

    let mdat = box_of(*b"mdat", sample_payload);
    let sample_offset = (ftyp.len() + 8) as u32;

    let time_box = full_box(
        *b"stts",
        0,
        0,
        &[
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            3000u32.to_be_bytes(),
        ]
        .concat(),
    );
    let chunk_map = full_box(
        *b"stsc",
        0,
        0,
        &[
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
        ]
        .concat(),
    );
    let size_box = full_box(
        *b"stsz",
        0,
        0,
        &[
            0u32.to_be_bytes(),
            1u32.to_be_bytes(),
            (sample_payload.len() as u32).to_be_bytes(),
        ]
        .concat(),
    );
    let offset_box = full_box(
        *b"stco",
        0,
        0,
        &[1u32.to_be_bytes(), sample_offset.to_be_bytes()].concat(),
    );
    let stbl = box_of(
        *b"stbl",
        &[sample_desc, time_box, chunk_map, size_box, offset_box].concat(),
    );
    let minf = box_of(*b"minf", &stbl);
    let mut mdhd = vec![0u8; 8];
    mdhd.extend_from_slice(&90_000u32.to_be_bytes());
    mdhd.extend_from_slice(&3000u32.to_be_bytes());
    mdhd.extend_from_slice(&[0u8; 4]);
    let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"vide");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let trak = box_of(
        *b"trak",
        &[
            tkhd_with_matrix(1, identity, 1920, 1080),
            box_of(*b"mdia", &[mdhd, hdlr, minf].concat()),
        ]
        .concat(),
    );
    let moov = box_of(*b"moov", &trak);
    [ftyp, mdat, moov].concat()
}

fn build_aac_mp4a_box() -> Vec<u8> {
    let asc = [0x11u8, 0x90];
    let dsi = [0x05, asc.len() as u8, asc[0], asc[1]];
    let mut dec_cfg = vec![0x04, (13 + dsi.len()) as u8, 0x40, 0x15];
    dec_cfg.extend_from_slice(&[0u8; 11]);
    dec_cfg.extend_from_slice(&dsi);
    let mut es_desc = vec![0x03, (3 + dec_cfg.len()) as u8, 0, 1, 0];
    es_desc.extend_from_slice(&dec_cfg);
    let esds = full_box(*b"esds", 0, 0, &es_desc);
    let mut mp4a = vec![0u8; 16];
    mp4a.extend_from_slice(&2u16.to_be_bytes());
    mp4a.extend_from_slice(&16u16.to_be_bytes());
    mp4a.extend_from_slice(&0u32.to_be_bytes());
    mp4a.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
    mp4a.extend_from_slice(&esds);
    box_of(*b"mp4a", &mp4a)
}

mod parse;
mod validation;
