use crate::nal::{Bits, unescape};

use super::{H264Error, IDR, MAX_DPB, Pps, Sps, is_slice, within};

/// Maximum slice NAL bytes unescaped when reading an H.264 slice header
/// (covers explicit weighted prediction tables and MMCO lists without copying
/// multi-megabyte slice payloads).
const MAX_SLICE_HEADER_BYTES: usize = 2048;

/// Memory management control operation parsed from `dec_ref_pic_marking`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mmco {
    /// Op 1: mark short-term reference picture unused for reference.
    UnusedShortTerm { difference_of_pic_nums_minus1: u32 },
    /// Op 2: mark long-term reference picture unused for reference.
    UnusedLongTerm { long_term_pic_num: u32 },
    /// Op 3: assign long-term frame index to a short-term reference picture.
    AssignLongTerm {
        difference_of_pic_nums_minus1: u32,
        long_term_frame_idx: u32,
    },
    /// Op 4: set max long-term frame index (`max_plus1 == 0` removes all long-term refs).
    MaxLongTerm { max_long_term_frame_idx_plus1: u32 },
    /// Op 5: mark all reference pictures unused and reset POC and `frame_num`.
    ClearAll,
    /// Op 6: mark the current picture as a long-term reference.
    MarkCurrentLongTerm { long_term_frame_idx: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
    pub nal_ref_idc: u8,
    pub is_idr: bool,
    pub slice_type: u8,
    pub pps_id: u8,
    pub frame_num: u16,
    pub idr_pic_id: u16,
    pub pic_order_cnt_lsb: u32,
    pub delta_pic_order_cnt: [i32; 2],
    pub long_term_reference_flag: bool,
    pub mmco: Vec<Mmco>,
}

impl SliceHeader {
    #[must_use]
    pub fn is_reference(&self) -> bool {
        self.nal_ref_idc != 0
    }

    #[must_use]
    pub fn is_intra(&self) -> bool {
        self.slice_type == 2 || self.slice_type == 4
    }

    #[must_use]
    pub fn has_mmco5(&self) -> bool {
        self.mmco.contains(&Mmco::ClearAll)
    }
}

fn skip_ref_list_mod(bits: &mut Bits<'_>) -> Option<()> {
    if bits.bit()? != 1 {
        return Some(());
    }
    loop {
        match bits.golomb()? {
            0..=2 => {
                bits.golomb()?;
            }
            3 => return Some(()),
            _ => return None,
        }
    }
}

fn skip_ref_pic_list_modification(bits: &mut Bits<'_>, slice_type: u8) -> Option<()> {
    if matches!(slice_type, 0 | 1 | 3) {
        skip_ref_list_mod(bits)?;
    }
    if slice_type == 1 {
        skip_ref_list_mod(bits)?;
    }
    Some(())
}

fn skip_pred_weight_list(bits: &mut Bits<'_>, active_minus1: u32) -> Option<()> {
    for _ in 0..=active_minus1 {
        if bits.bit()? == 1 {
            bits.signed_golomb()?;
            bits.signed_golomb()?;
        }
        if bits.bit()? == 1 {
            for _ in 0..2 {
                bits.signed_golomb()?;
                bits.signed_golomb()?;
            }
        }
    }
    Some(())
}

fn skip_pred_weight_table(
    bits: &mut Bits<'_>,
    slice_type: u8,
    l0_active_minus1: u32,
    l1_active_minus1: u32,
) -> Option<()> {
    bits.golomb()?; // luma_log2_weight_denom
    bits.golomb()?; // chroma_log2_weight_denom (4:2:0)
    skip_pred_weight_list(bits, l0_active_minus1)?;
    if slice_type == 1 {
        skip_pred_weight_list(bits, l1_active_minus1)?;
    }
    Some(())
}

fn parse_slice_poc(
    bits: &mut Bits<'_>,
    sps: &Sps,
    pps: &Pps,
) -> Result<(u32, [i32; 2]), H264Error> {
    let mut pic_order_cnt_lsb = 0u32;
    let mut delta_pic_order_cnt = [0i32; 2];
    match sps.pic_order_cnt_type {
        0 => {
            let poc_bits = u32::from(sps.log2_max_pic_order_cnt_lsb_minus4) + 4;
            pic_order_cnt_lsb = bits.read(poc_bits).ok_or(H264Error::Short("slice"))?;
            if pps.bottom_field_pic_order_in_frame_present {
                let _delta_bottom = bits.signed_golomb().ok_or(H264Error::Short("slice"))?;
            }
        }
        1 if !sps.delta_pic_order_always_zero => {
            delta_pic_order_cnt[0] = bits.signed_golomb().ok_or(H264Error::Short("slice"))?;
            if pps.bottom_field_pic_order_in_frame_present {
                delta_pic_order_cnt[1] = bits.signed_golomb().ok_or(H264Error::Short("slice"))?;
            }
        }
        _ => {}
    }
    Ok((pic_order_cnt_lsb, delta_pic_order_cnt))
}

fn parse_mmco_op(bits: &mut Bits<'_>, op: u32) -> Result<Mmco, H264Error> {
    match op {
        1 => Ok(Mmco::UnusedShortTerm {
            difference_of_pic_nums_minus1: within(
                bits.golomb().ok_or(H264Error::Short("slice mmco 1"))?,
                65_535,
                "difference_of_pic_nums_minus1",
            )?,
        }),
        2 => Ok(Mmco::UnusedLongTerm {
            long_term_pic_num: within(
                bits.golomb().ok_or(H264Error::Short("slice mmco 2"))?,
                65_535,
                "long_term_pic_num",
            )?,
        }),
        3 => Ok(Mmco::AssignLongTerm {
            difference_of_pic_nums_minus1: within(
                bits.golomb().ok_or(H264Error::Short("slice mmco 3"))?,
                65_535,
                "difference_of_pic_nums_minus1",
            )?,
            long_term_frame_idx: within(
                bits.golomb().ok_or(H264Error::Short("slice mmco 3"))?,
                MAX_DPB as u32,
                "long_term_frame_idx",
            )?,
        }),
        4 => Ok(Mmco::MaxLongTerm {
            max_long_term_frame_idx_plus1: within(
                bits.golomb().ok_or(H264Error::Short("slice mmco 4"))?,
                (MAX_DPB + 1) as u32,
                "max_long_term_frame_idx_plus1",
            )?,
        }),
        5 => Ok(Mmco::ClearAll),
        6 => Ok(Mmco::MarkCurrentLongTerm {
            long_term_frame_idx: within(
                bits.golomb().ok_or(H264Error::Short("slice mmco 6"))?,
                MAX_DPB as u32,
                "long_term_frame_idx",
            )?,
        }),
        _ => Err(H264Error::OutOfRange("memory_management_control_operation")),
    }
}

fn parse_dec_ref_pic_marking(
    bits: &mut Bits<'_>,
    is_idr: bool,
) -> Result<(bool, Vec<Mmco>), H264Error> {
    if is_idr {
        let _no_output_of_prior_pics = bits.bit().ok_or(H264Error::Short("slice marking"))?;
        let long_term = bits.bit().ok_or(H264Error::Short("slice marking"))? == 1;
        return Ok((long_term, Vec::new()));
    }
    let mut mmco = Vec::new();
    if bits.bit().ok_or(H264Error::Short("slice marking"))? != 1 {
        return Ok((false, mmco));
    }
    for _ in 0..64 {
        let op = bits.golomb().ok_or(H264Error::Short("slice mmco"))?;
        if op == 0 {
            break;
        }
        mmco.push(parse_mmco_op(bits, op)?);
    }
    Ok((false, mmco))
}

/// Parses an H.264 slice header NAL unit (IDR = 5 or non-IDR = 1).
///
/// # Errors
/// When the slice header is truncated, references an unknown PPS/SPS, or uses
/// interlaced field coding.
pub fn parse_slice(
    unit: &[u8],
    of_picture: impl Fn(u32) -> Option<(Pps, Sps)>,
) -> Result<SliceHeader, H264Error> {
    let first = *unit.first().ok_or(H264Error::Short("slice"))?;
    let nal_ref_idc = (first >> 5) & 3;
    let kind = first & 0x1f;
    if !is_slice(kind) {
        return Err(H264Error::Short("slice"));
    }
    let is_idr = kind == IDR;
    let head = &unit[1..unit.len().min(1 + MAX_SLICE_HEADER_BYTES)];
    let rbsp = unescape(head);
    let mut bits = Bits::new(&rbsp);

    let _first_mb_in_slice = bits.golomb().ok_or(H264Error::Short("slice"))?;
    let slice_type = (bits.golomb().ok_or(H264Error::Short("slice"))? % 5) as u8;
    let pps_id = bits.golomb().ok_or(H264Error::Short("slice"))?;
    let (pps, sps) = of_picture(pps_id).ok_or(H264Error::NoParameterSet(pps_id))?;

    let frame_num_bits = u32::from(sps.log2_max_frame_num_minus4) + 4;
    let frame_num = bits.read(frame_num_bits).ok_or(H264Error::Short("slice"))? as u16;
    if !sps.frame_mbs_only && bits.bit().ok_or(H264Error::Short("slice"))? == 1 {
        return Err(H264Error::Unsupported("interlaced field pictures"));
    }
    let idr_pic_id = if is_idr {
        within(
            bits.golomb().ok_or(H264Error::Short("slice"))?,
            65_535,
            "idr_pic_id",
        )? as u16
    } else {
        0
    };
    let (pic_order_cnt_lsb, delta_pic_order_cnt) = parse_slice_poc(&mut bits, &sps, &pps)?;
    skip_slice_pred_tables(&mut bits, slice_type, &pps)?;
    let (long_term_reference_flag, mmco) = if nal_ref_idc != 0 {
        parse_dec_ref_pic_marking(&mut bits, is_idr)?
    } else {
        (false, Vec::new())
    };

    Ok(SliceHeader {
        nal_ref_idc,
        is_idr,
        slice_type,
        pps_id: pps.id,
        frame_num,
        idr_pic_id,
        pic_order_cnt_lsb,
        delta_pic_order_cnt,
        long_term_reference_flag,
        mmco,
    })
}

fn skip_slice_pred_tables(bits: &mut Bits<'_>, slice_type: u8, pps: &Pps) -> Result<(), H264Error> {
    if pps.redundant_pic_cnt_present {
        bits.golomb().ok_or(H264Error::Short("slice"))?;
    }
    if slice_type == 1 {
        bits.bit().ok_or(H264Error::Short("slice"))?; // direct_spatial_mv_pred_flag
    }
    let (l0_active_minus1, l1_active_minus1) = parse_ref_idx_overrides(bits, slice_type, pps)?;
    skip_ref_pic_list_modification(bits, slice_type)
        .ok_or(H264Error::Short("slice ref list mod"))?;
    if (pps.weighted_pred && matches!(slice_type, 0 | 3))
        || (pps.weighted_bipred_idc == 1 && slice_type == 1)
    {
        skip_pred_weight_table(bits, slice_type, l0_active_minus1, l1_active_minus1)
            .ok_or(H264Error::Short("slice pred weight"))?;
    }
    Ok(())
}

fn parse_ref_idx_overrides(
    bits: &mut Bits<'_>,
    slice_type: u8,
    pps: &Pps,
) -> Result<(u32, u32), H264Error> {
    let mut l0 = u32::from(pps.num_ref_idx_l0_default_active_minus1);
    let mut l1 = u32::from(pps.num_ref_idx_l1_default_active_minus1);
    if matches!(slice_type, 0 | 1 | 3) && bits.bit().ok_or(H264Error::Short("slice"))? == 1 {
        l0 = within(
            bits.golomb().ok_or(H264Error::Short("slice"))?,
            31,
            "num_ref_idx_l0_active_minus1",
        )?;
        if slice_type == 1 {
            l1 = within(
                bits.golomb().ok_or(H264Error::Short("slice"))?,
                31,
                "num_ref_idx_l1_active_minus1",
            )?;
        }
    }
    Ok((l0, l1))
}
