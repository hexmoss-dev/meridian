//! What a decoder on the GPU has to be told of an H.265 stream, which it does
//! not read for itself: its parameter sets, each picture's slice header and
//! which earlier pictures it refers to. Main profile only, the one streams are
//! coded in.

use crate::{
    nal::{Bits, unescape},
    place::Depth,
};

pub const VPS: u8 = 32;
pub const SPS: u8 = 33;
pub const PPS: u8 = 34;
const IDR_W_RADL: u8 = 19;
const IDR_N_LP: u8 = 20;
const CRA: u8 = 21;
const FIRST_IRAP: u8 = 16;
const LAST_IRAP: u8 = 23;

const MAX_DPB: usize = 16;
pub const MAX_SUB_LAYERS: usize = 7;
/// The largest step between two pictures of a short-term set, less one.
const MAX_DELTA: u32 = (1 << 15) - 1;
const MAX_TILE_COLUMNS_MINUS1: u32 = 19;
const MAX_TILE_ROWS_MINUS1: u32 = 21;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum H265Error {
    #[error("a {0} ends too soon")]
    Short(&'static str),
    #[error("the stream uses {0}, which is not decoded here")]
    Unsupported(&'static str),
    #[error("a picture refers to parameter set {0}, which was never told")]
    NoParameterSet(u32),
    #[error("the stream's {0} is out of its range")]
    OutOfRange(&'static str),
}

fn within(value: u32, most: u32, name: &'static str) -> Result<u32, H265Error> {
    if value <= most {
        Ok(value)
    } else {
        Err(H265Error::OutOfRange(name))
    }
}

macro_rules! get {
    ($read:expr) => {
        match $read {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

mod references;
mod slice;

pub use self::{
    references::{Kept, PictureReferences, References},
    slice::{LongTerm, SliceHeader, parse_slice, slice_quantizer},
};

/// The general part of a profile, tier and level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileTierLevel {
    pub tier: bool,
    pub profile: u8,
    pub progressive: bool,
    pub interlaced: bool,
    pub non_packed: bool,
    pub frame_only: bool,
    pub level: u8,
}

fn profile_tier_level(bits: &mut Bits<'_>, sub_layers_minus1: usize) -> Option<ProfileTierLevel> {
    bits.skip(2)?;
    let tier = bits.bit()? == 1;
    let profile = bits.read(5)? as u8;
    bits.skip(32)?;
    let progressive = bits.bit()? == 1;
    let interlaced = bits.bit()? == 1;
    let non_packed = bits.bit()? == 1;
    let frame_only = bits.bit()? == 1;
    bits.skip(44)?;
    let level = bits.read(8)? as u8;
    let mut present = Vec::with_capacity(sub_layers_minus1);
    for _ in 0..sub_layers_minus1 {
        present.push((bits.bit()? == 1, bits.bit()? == 1));
    }
    if sub_layers_minus1 > 0 {
        bits.skip(2 * (8 - sub_layers_minus1))?;
    }
    for (has_profile, has_level) in present {
        bits.skip(usize::from(has_profile) * 88 + usize::from(has_level) * 8)?;
    }
    Some(ProfileTierLevel {
        tier,
        profile,
        progressive,
        interlaced,
        non_packed,
        frame_only,
        level,
    })
}

/// How many pictures each temporal layer needs kept, reordered and delayed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Buffering {
    pub max_dec_minus1: [u8; MAX_SUB_LAYERS],
    pub max_reorder: [u8; MAX_SUB_LAYERS],
    pub max_latency_plus1: [u32; MAX_SUB_LAYERS],
}

fn buffering(
    bits: &mut Bits<'_>,
    sub_layers_minus1: usize,
) -> Result<Option<(bool, Buffering)>, H265Error> {
    let all = get!(bits.bit()) == 1;
    let mut read = Buffering::default();
    let first = if all { 0 } else { sub_layers_minus1 };
    for layer in first..=sub_layers_minus1 {
        read.max_dec_minus1[layer] = within(
            get!(bits.golomb()),
            MAX_DPB as u32 - 1,
            "max_dec_pic_buffering_minus1",
        )? as u8;
        read.max_reorder[layer] = get!(bits.golomb()) as u8;
        read.max_latency_plus1[layer] = get!(bits.golomb());
    }
    // Told only for the highest layer, it holds for the lower ones too.
    for layer in 0..first {
        read.max_dec_minus1[layer] = read.max_dec_minus1[first];
        read.max_reorder[layer] = read.max_reorder[first];
        read.max_latency_plus1[layer] = read.max_latency_plus1[first];
    }
    Ok(Some((all, read)))
}

fn sub_layers(bits: &mut Bits<'_>, name: &'static str) -> Result<Option<usize>, H265Error> {
    let read = get!(bits.read(3));
    Ok(Some(within(read, MAX_SUB_LAYERS as u32 - 1, name)? as usize))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vps {
    pub id: u8,
    pub sub_layers_minus1: u8,
    pub temporal_nesting: bool,
    pub ordering_info_present: bool,
    pub profile: ProfileTierLevel,
    pub buffering: Buffering,
}

/// # Errors
/// When it is cut short, or holds a value out of its range.
pub fn parse_vps(unit: &[u8]) -> Result<Vps, H265Error> {
    let short = H265Error::Short("video parameter set");
    let rbsp = unescape(unit.get(2..).ok_or_else(|| short.clone())?);
    read_vps(&mut Bits::new(&rbsp))?.ok_or(short)
}

fn read_vps(bits: &mut Bits<'_>) -> Result<Option<Vps>, H265Error> {
    let id = get!(bits.read(4)) as u8;
    get!(bits.skip(2 + 6));
    let sub_layers_minus1 = get!(sub_layers(bits, "vps_max_sub_layers_minus1")?);
    let temporal_nesting = get!(bits.bit()) == 1;
    get!(bits.skip(16));
    let profile = get!(profile_tier_level(bits, sub_layers_minus1));
    let (ordering_info_present, buffering) = get!(buffering(bits, sub_layers_minus1)?);
    Ok(Some(Vps {
        id,
        sub_layers_minus1: sub_layers_minus1 as u8,
        temporal_nesting,
        ordering_info_present,
        profile,
        buffering,
    }))
}

/// A short-term reference picture set, as coded and as it comes out: the
/// distances back and forward of the pictures it keeps, each with whether the
/// picture it belongs to may refer to it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortTermSet {
    pub predicted: bool,
    pub delta_index_minus1: u32,
    pub delta_sign: bool,
    pub abs_delta_minus1: u32,
    pub used_by_curr: u32,
    pub use_delta: u32,
    /// How many pictures the set it was predicted from keeps.
    pub reference_count: u8,
    pub before: Vec<(i32, bool)>,
    pub after: Vec<(i32, bool)>,
}

impl ShortTermSet {
    /// How far apart each is from the one before it, less one, as a decoder
    /// is told.
    pub fn steps_minus1(deltas: &[(i32, bool)]) -> [u16; MAX_DPB] {
        let mut steps = [0; MAX_DPB];
        let mut from = 0;
        for (step, (delta, _)) in steps.iter_mut().zip(deltas) {
            *step = (delta.abs_diff(from).saturating_sub(1)) as u16;
            from = *delta;
        }
        steps
    }

    /// The bits of who may be referred to, the first delta the lowest.
    pub fn used_bits(deltas: &[(i32, bool)]) -> u16 {
        deltas
            .iter()
            .enumerate()
            .fold(0, |bits, (at, (_, used))| bits | (u16::from(*used) << at))
    }
}

fn short_term_set(
    bits: &mut Bits<'_>,
    index: usize,
    count: usize,
    earlier: &[ShortTermSet],
) -> Result<Option<ShortTermSet>, H265Error> {
    let predicted = index != 0 && get!(bits.bit()) == 1;
    if !predicted {
        let most = MAX_DPB as u32;
        let negative = within(get!(bits.golomb()), most, "num_negative_pics")?;
        let positive = within(get!(bits.golomb()), most - negative, "num_positive_pics")?;
        let (negative, positive) = (negative as usize, positive as usize);
        let mut read_side = |sign: i32,
                             length: usize,
                             name: &'static str|
         -> Result<Option<Vec<(i32, bool)>>, H265Error> {
            let mut delta = 0;
            let mut side = Vec::with_capacity(length);
            for _ in 0..length {
                let step = within(get!(bits.golomb()), MAX_DELTA, name)?;
                delta += sign * (step.cast_signed() + 1);
                side.push((delta, get!(bits.bit()) == 1));
            }
            Ok(Some(side))
        };
        let before = get!(read_side(-1, negative, "delta_poc_s0_minus1")?);
        let after = get!(read_side(1, positive, "delta_poc_s1_minus1")?);
        return Ok(Some(ShortTermSet {
            before,
            after,
            ..ShortTermSet::default()
        }));
    }
    let delta_index_minus1 = if index == count {
        get!(bits.golomb())
    } else {
        0
    };
    let reference = get!(
        index
            .checked_sub(delta_index_minus1 as usize + 1)
            .and_then(|at| earlier.get(at))
    );
    let delta_sign = get!(bits.bit()) == 1;
    let abs_delta_minus1 = within(get!(bits.golomb()), MAX_DELTA, "abs_delta_rps_minus1")?;
    let delta = (1 - 2 * i32::from(delta_sign)) * (abs_delta_minus1.cast_signed() + 1);
    let kept = reference.before.len() + reference.after.len();
    let (mut used_by_curr, mut use_delta) = (0, 0);
    let mut flags = Vec::with_capacity(kept + 1);
    for at in 0..=kept {
        let used = get!(bits.bit()) == 1;
        let delta_used = used || get!(bits.bit()) == 1;
        used_by_curr |= u32::from(used) << at;
        use_delta |= u32::from(delta_used) << at;
        flags.push((used, delta_used));
    }
    // The equations 7-61 and 7-62: the reference's pictures moved by `delta`,
    // those on the wanted side, nearest first.
    let (before_count, after_count) = (reference.before.len(), reference.after.len());
    let mut before = Vec::new();
    for at in (0..after_count).rev() {
        let moved = reference.after[at].0 + delta;
        if moved < 0 && flags[before_count + at].1 {
            before.push((moved, flags[before_count + at].0));
        }
    }
    if delta < 0 && flags[kept].1 {
        before.push((delta, flags[kept].0));
    }
    for ((earlier, _), (used, kept_on)) in reference.before.iter().zip(&flags) {
        let moved = earlier + delta;
        if moved < 0 && *kept_on {
            before.push((moved, *used));
        }
    }
    let mut after = Vec::new();
    for at in (0..before_count).rev() {
        let moved = reference.before[at].0 + delta;
        if moved > 0 && flags[at].1 {
            after.push((moved, flags[at].0));
        }
    }
    if delta > 0 && flags[kept].1 {
        after.push((delta, flags[kept].0));
    }
    for at in 0..after_count {
        let moved = reference.after[at].0 + delta;
        if moved > 0 && flags[before_count + at].1 {
            after.push((moved, flags[before_count + at].0));
        }
    }
    // A set predicted from another may keep one picture more than it.
    if before.len() + after.len() > MAX_DPB {
        return Err(H265Error::OutOfRange("NumDeltaPocs"));
    }
    Ok(Some(ShortTermSet {
        predicted: true,
        delta_index_minus1,
        delta_sign,
        abs_delta_minus1,
        used_by_curr,
        use_delta,
        reference_count: kept as u8,
        before,
        after,
    }))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pcm {
    pub luma_bits_minus1: u8,
    pub chroma_bits_minus1: u8,
    pub log2_min_size_minus3: u8,
    pub log2_diff_size: u8,
    pub loop_filter_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    pub vps_id: u8,
    pub id: u8,
    pub sub_layers_minus1: u8,
    pub temporal_nesting: bool,
    pub profile: ProfileTierLevel,
    pub chroma_format: u8,
    pub width: u32,
    pub height: u32,
    /// Left, right, top and bottom, in chroma samples.
    pub crop: Option<[u32; 4]>,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub log2_max_poc_lsb_minus4: u8,
    pub ordering_info_present: bool,
    pub buffering: Buffering,
    pub log2_min_cb_minus3: u8,
    pub log2_diff_cb: u8,
    pub log2_min_tb_minus2: u8,
    pub log2_diff_tb: u8,
    pub max_depth_inter: u8,
    pub max_depth_intra: u8,
    pub amp: bool,
    pub sao: bool,
    pub pcm: Option<Pcm>,
    pub short_term_sets: Vec<ShortTermSet>,
    pub long_term_present: bool,
    pub long_term_poc_lsb: Vec<u32>,
    pub long_term_used: Vec<bool>,
    pub temporal_mvp: bool,
    pub strong_intra: bool,
    pub signal: Signal,
}

/// How a stream's samples stand for colors, as its parameters say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signal {
    /// Whether luma and chroma use the full sample range.
    pub full_range: bool,
    /// Its number among H.273's matrix coefficients; 2 when unsaid.
    pub matrix: u8,
}

impl Signal {
    /// How much red and blue make up luma, by its matrix; BT.601's for one
    /// unsaid or not known here, as streams are coded unless they say.
    pub fn weights(self) -> (f32, f32) {
        match self.matrix {
            1 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        }
    }
}

impl Default for Signal {
    fn default() -> Self {
        Self {
            full_range: false,
            matrix: 2,
        }
    }
}

impl Sps {
    /// How many bits its samples take.
    pub fn depth(&self) -> Depth {
        if self.bit_depth_luma_minus8 == 2 {
            Depth::Ten
        } else {
            Depth::Eight
        }
    }

    /// The largest number of pictures it keeps as references.
    pub fn references(&self) -> usize {
        let top = usize::from(self.sub_layers_minus1);
        usize::from(self.buffering.max_dec_minus1[top]) + 1
    }

    /// What shows of a picture.
    pub fn shown_size(&self) -> (u32, u32) {
        match self.crop {
            Some([left, right, top, bottom]) => (
                self.width
                    .saturating_sub(left.saturating_add(right).saturating_mul(2)),
                self.height
                    .saturating_sub(top.saturating_add(bottom).saturating_mul(2)),
            ),
            None => (self.width, self.height),
        }
    }
}

/// H.265 Level 6.2 8K ceiling with 2x headroom, matching `AVCodec`'s dimension cap.
const MAX_LUMA_DIMENSION: u32 = 16384;

/// # Errors
/// When it is cut short, or uses what is not decoded here.
pub fn parse_sps(unit: &[u8]) -> Result<Sps, H265Error> {
    let short = H265Error::Short("sequence parameter set");
    let rbsp = unescape(unit.get(2..).ok_or_else(|| short.clone())?);
    read_sps(&mut Bits::new(&rbsp))?.ok_or(short)
}

/// Returns `(pic_width_in_luma_samples, pic_height_in_luma_samples)` from an
/// H.265 SPS NAL unit for any chroma format (including monochrome alpha).
///
/// # Errors
/// When the SPS is truncated or carries out-of-range header fields.
pub fn sps_size(unit: &[u8]) -> Result<(u32, u32), H265Error> {
    let short = H265Error::Short("sequence parameter set");
    let rbsp = unescape(unit.get(2..).ok_or_else(|| short.clone())?);
    let mut bits = Bits::new(&rbsp);
    let _vps_id = bits.read(4).ok_or_else(|| short.clone())?;
    let sub_layers_minus1 =
        sub_layers(&mut bits, "sps_max_sub_layers_minus1")?.ok_or_else(|| short.clone())?;
    let _temporal_nesting = bits.bit().ok_or_else(|| short.clone())?;
    let _profile = profile_tier_level(&mut bits, sub_layers_minus1).ok_or_else(|| short.clone())?;
    let _id = within(
        bits.golomb().ok_or_else(|| short.clone())?,
        15,
        "sps_seq_parameter_set_id",
    )?;
    let chroma_format = within(
        bits.golomb().ok_or_else(|| short.clone())?,
        3,
        "chroma_format_idc",
    )?;
    if chroma_format == 3 {
        let _separate_colour_plane = bits.bit().ok_or_else(|| short.clone())?;
    }
    let width = bits.golomb().ok_or_else(|| short.clone())?;
    let height = bits.golomb().ok_or_else(|| short.clone())?;
    Ok((width, height))
}

fn read_sps(bits: &mut Bits<'_>) -> Result<Option<Sps>, H265Error> {
    let vps_id = get!(bits.read(4)) as u8;
    let sub_layers_minus1 = get!(sub_layers(bits, "sps_max_sub_layers_minus1")?);
    let temporal_nesting = get!(bits.bit()) == 1;
    let profile = get!(profile_tier_level(bits, sub_layers_minus1));
    let id = within(get!(bits.golomb()), 15, "sps_seq_parameter_set_id")? as u8;
    let chroma_format = get!(bits.golomb()) as u8;
    if chroma_format != 1 {
        return Err(H265Error::Unsupported("anything but 4:2:0"));
    }
    let width = get!(bits.golomb());
    let height = get!(bits.golomb());
    if width == 0 || height == 0 || width > MAX_LUMA_DIMENSION || height > MAX_LUMA_DIMENSION {
        return Err(H265Error::OutOfRange("pic_size_in_luma_samples"));
    }
    let crop = if get!(bits.bit()) == 1 {
        Some(get!(read_conformance_window(bits, width, height)?))
    } else {
        None
    };
    let bit_depth_luma_minus8 = get!(bits.golomb()) as u8;
    let bit_depth_chroma_minus8 = get!(bits.golomb()) as u8;
    if !matches!(
        (bit_depth_luma_minus8, bit_depth_chroma_minus8),
        (0, 0) | (2, 2)
    ) {
        return Err(H265Error::Unsupported("samples of other than 8 or 10 bits"));
    }
    let log2_max_poc_lsb_minus4 =
        within(get!(bits.golomb()), 12, "log2_max_pic_order_cnt_lsb_minus4")? as u8;
    let (ordering_info_present, buffering) = get!(buffering(bits, sub_layers_minus1)?);
    let smallest_block = get!(bits.golomb());
    let block_range = get!(bits.golomb());
    let smallest_transform = get!(bits.golomb());
    let transform_range = get!(bits.golomb());
    block_sizes(
        smallest_block,
        block_range,
        smallest_transform,
        transform_range,
    )?;
    let max_depth_inter = get!(bits.golomb()) as u8;
    let max_depth_intra = get!(bits.golomb()) as u8;
    if get!(bits.bit()) == 1 {
        return Err(H265Error::Unsupported("scaling lists"));
    }
    let amp = get!(bits.bit()) == 1;
    let sao = get!(bits.bit()) == 1;
    let pcm = if get!(bits.bit()) == 1 {
        Some(get!(read_pcm(bits)))
    } else {
        None
    };
    let short_term_sets = get!(read_short_term_sets(bits)?);
    let (long_term_present, long_term_poc_lsb, long_term_used) =
        get!(read_long_term_refs(bits, log2_max_poc_lsb_minus4));
    let temporal_mvp = get!(bits.bit()) == 1;
    let strong_intra = get!(bits.bit()) == 1;
    let signal = if bits.bit() == Some(1) {
        video_signal(bits).unwrap_or_default()
    } else {
        Signal::default()
    };
    Ok(Some(Sps {
        vps_id,
        id,
        sub_layers_minus1: sub_layers_minus1 as u8,
        temporal_nesting,
        profile,
        chroma_format,
        width,
        height,
        crop,
        bit_depth_luma_minus8,
        bit_depth_chroma_minus8,
        log2_max_poc_lsb_minus4,
        ordering_info_present,
        buffering,
        log2_min_cb_minus3: smallest_block as u8,
        log2_diff_cb: block_range as u8,
        log2_min_tb_minus2: smallest_transform as u8,
        log2_diff_tb: transform_range as u8,
        max_depth_inter,
        max_depth_intra,
        amp,
        sao,
        pcm,
        short_term_sets,
        long_term_present,
        long_term_poc_lsb,
        long_term_used,
        temporal_mvp,
        strong_intra,
        signal,
    }))
}

fn read_conformance_window(
    bits: &mut Bits<'_>,
    width: u32,
    height: u32,
) -> Result<Option<[u32; 4]>, H265Error> {
    let left = get!(bits.golomb());
    let right = get!(bits.golomb());
    let top = get!(bits.golomb());
    let bottom = get!(bits.golomb());
    let crop_w = left
        .checked_add(right)
        .and_then(|sum| sum.checked_mul(2))
        .ok_or(H265Error::OutOfRange("conformance_window"))?;
    let crop_h = top
        .checked_add(bottom)
        .and_then(|sum| sum.checked_mul(2))
        .ok_or(H265Error::OutOfRange("conformance_window"))?;
    if crop_w >= width || crop_h >= height {
        return Err(H265Error::OutOfRange("conformance_window"));
    }
    Ok(Some([left, right, top, bottom]))
}

fn read_pcm(bits: &mut Bits<'_>) -> Option<Pcm> {
    let luma_bits_minus1 = bits.read(4)? as u8;
    let chroma_bits_minus1 = bits.read(4)? as u8;
    let log2_min_size_minus3 = bits.golomb()? as u8;
    let log2_diff_size = bits.golomb()? as u8;
    Some(Pcm {
        luma_bits_minus1,
        chroma_bits_minus1,
        log2_min_size_minus3,
        log2_diff_size,
        loop_filter_disabled: bits.bit()? == 1,
    })
}

fn read_short_term_sets(bits: &mut Bits<'_>) -> Result<Option<Vec<ShortTermSet>>, H265Error> {
    let set_count = get!(bits.golomb()) as usize;
    if set_count > 64 {
        return Ok(None);
    }
    let mut short_term_sets = Vec::with_capacity(set_count);
    for index in 0..set_count {
        let set = get!(short_term_set(bits, index, set_count, &short_term_sets)?);
        short_term_sets.push(set);
    }
    Ok(Some(short_term_sets))
}

fn read_long_term_refs(
    bits: &mut Bits<'_>,
    log2_max_poc_lsb_minus4: u8,
) -> Option<(bool, Vec<u32>, Vec<bool>)> {
    let present = bits.bit()? == 1;
    let (mut poc_lsb, mut used) = (Vec::new(), Vec::new());
    if present {
        let count = bits.golomb()?;
        if count > 32 {
            return None;
        }
        for _ in 0..count {
            poc_lsb.push(bits.read(u32::from(log2_max_poc_lsb_minus4) + 4)?);
            used.push(bits.bit()? == 1);
        }
    }
    Some((present, poc_lsb, used))
}

/// Refuses coding and transform block sizes out of 7.4.3.2.1's ranges, the
/// sizes a decoder lays its work out by: coding tree blocks of 16 to 64,
/// transform blocks smaller than the smallest coding block and at most 32.
fn block_sizes(
    smallest_block_minus3: u32,
    block_range: u32,
    smallest_transform_minus2: u32,
    transform_range: u32,
) -> Result<(), H265Error> {
    let smallest_block = smallest_block_minus3.saturating_add(3);
    let tree_block = smallest_block.saturating_add(block_range);
    let smallest_transform = smallest_transform_minus2.saturating_add(2);
    let largest_transform = smallest_transform.saturating_add(transform_range);
    if !(4..=6).contains(&tree_block) {
        return Err(H265Error::OutOfRange(
            "log2_diff_max_min_luma_coding_block_size",
        ));
    }
    if smallest_transform >= smallest_block {
        return Err(H265Error::OutOfRange(
            "log2_min_luma_transform_block_size_minus2",
        ));
    }
    if largest_transform > tree_block.min(5) {
        return Err(H265Error::OutOfRange(
            "log2_diff_max_min_luma_transform_block_size",
        ));
    }
    Ok(())
}

fn video_signal(bits: &mut Bits<'_>) -> Option<Signal> {
    if bits.bit()? == 1 {
        const EXTENDED_SAR: u32 = 255;
        if bits.read(8)? == EXTENDED_SAR {
            bits.read(32)?;
        }
    }
    if bits.bit()? == 1 {
        bits.bit()?;
    }
    if bits.bit()? == 0 {
        return Some(Signal::default());
    }
    bits.read(3)?;
    let full_range = bits.bit()? == 1;
    let matrix = if bits.bit()? == 1 {
        bits.read(16)?;
        bits.read(8)? as u8
    } else {
        2
    };
    Some(Signal { full_range, matrix })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tiles {
    pub uniform: bool,
    pub loop_filter_across: bool,
    pub columns_minus1: u8,
    pub rows_minus1: u8,
    pub column_widths_minus1: Vec<u16>,
    pub row_heights_minus1: Vec<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pps {
    pub id: u8,
    pub sps_id: u8,
    pub dependent_slices: bool,
    pub output_flag_present: bool,
    pub extra_slice_header_bits: u8,
    pub sign_hiding: bool,
    pub cabac_init_present: bool,
    pub ref_l0_default_minus1: u8,
    pub ref_l1_default_minus1: u8,
    pub init_qp_minus26: i8,
    pub constrained_intra: bool,
    pub transform_skip: bool,
    pub cu_qp_delta: bool,
    pub diff_cu_qp_delta_depth: u8,
    pub cb_qp_offset: i8,
    pub cr_qp_offset: i8,
    pub slice_chroma_qp_offsets: bool,
    pub weighted_pred: bool,
    pub weighted_bipred: bool,
    pub transquant_bypass: bool,
    pub tiles: Option<Tiles>,
    pub entropy_sync: bool,
    pub loop_filter_across_slices: bool,
    pub deblocking_control: bool,
    pub deblocking_override: bool,
    pub deblocking_disabled: bool,
    pub beta_offset_div2: i8,
    pub tc_offset_div2: i8,
    pub lists_modification: bool,
    pub log2_parallel_merge_minus2: u8,
    pub slice_header_extension: bool,
}

/// # Errors
/// When it is cut short, or uses what is not decoded here.
pub fn parse_pps(unit: &[u8]) -> Result<Pps, H265Error> {
    let short = H265Error::Short("picture parameter set");
    let rbsp = unescape(unit.get(2..).ok_or_else(|| short.clone())?);
    read_pps(&mut Bits::new(&rbsp))?.ok_or(short)
}

fn read_pps(bits: &mut Bits<'_>) -> Result<Option<Pps>, H265Error> {
    macro_rules! flag {
        () => {
            get!(bits.bit()) == 1
        };
    }
    let mut pps = Pps {
        id: within(get!(bits.golomb()), 63, "pps_pic_parameter_set_id")? as u8,
        sps_id: within(get!(bits.golomb()), 15, "pps_seq_parameter_set_id")? as u8,
        dependent_slices: flag!(),
        output_flag_present: flag!(),
        extra_slice_header_bits: get!(bits.read(3)) as u8,
        sign_hiding: flag!(),
        cabac_init_present: flag!(),
        ref_l0_default_minus1: get!(bits.golomb()) as u8,
        ref_l1_default_minus1: get!(bits.golomb()) as u8,
        init_qp_minus26: get!(bits.signed_golomb()) as i8,
        constrained_intra: flag!(),
        transform_skip: flag!(),
        cu_qp_delta: flag!(),
        ..Pps::default()
    };
    if pps.cu_qp_delta {
        pps.diff_cu_qp_delta_depth = get!(bits.golomb()) as u8;
    }
    pps.cb_qp_offset = get!(bits.signed_golomb()) as i8;
    pps.cr_qp_offset = get!(bits.signed_golomb()) as i8;
    pps.slice_chroma_qp_offsets = flag!();
    pps.weighted_pred = flag!();
    pps.weighted_bipred = flag!();
    pps.transquant_bypass = flag!();
    let has_tiles = flag!();
    pps.entropy_sync = flag!();
    if has_tiles {
        let mut tiles = Tiles {
            columns_minus1: within(
                get!(bits.golomb()),
                MAX_TILE_COLUMNS_MINUS1,
                "num_tile_columns_minus1",
            )? as u8,
            rows_minus1: within(
                get!(bits.golomb()),
                MAX_TILE_ROWS_MINUS1,
                "num_tile_rows_minus1",
            )? as u8,
            uniform: flag!(),
            ..Tiles::default()
        };
        if !tiles.uniform {
            for _ in 0..tiles.columns_minus1 {
                tiles.column_widths_minus1.push(get!(bits.golomb()) as u16);
            }
            for _ in 0..tiles.rows_minus1 {
                tiles.row_heights_minus1.push(get!(bits.golomb()) as u16);
            }
        }
        tiles.loop_filter_across = flag!();
        pps.tiles = Some(tiles);
    }
    pps.loop_filter_across_slices = flag!();
    pps.deblocking_control = flag!();
    if pps.deblocking_control {
        pps.deblocking_override = flag!();
        pps.deblocking_disabled = flag!();
        if !pps.deblocking_disabled {
            pps.beta_offset_div2 = get!(bits.signed_golomb()) as i8;
            pps.tc_offset_div2 = get!(bits.signed_golomb()) as i8;
        }
    }
    if flag!() {
        return Err(H265Error::Unsupported("scaling lists"));
    }
    pps.lists_modification = flag!();
    pps.log2_parallel_merge_minus2 = get!(bits.golomb()) as u8;
    pps.slice_header_extension = flag!();
    Ok(Some(pps))
}

/// The unit's type, from its first byte.
pub fn nal_type(unit: &[u8]) -> Option<u8> {
    unit.first().map(|first| (first >> 1) & 0x3f)
}

/// Whether the unit is a slice of a picture.
pub fn is_slice(kind: u8) -> bool {
    kind < 32
}

#[cfg(test)]
mod tests;
