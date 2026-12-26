use crate::nal::{Bits, unescape};

use super::{
    CRA, FIRST_IRAP, H265Error, IDR_N_LP, IDR_W_RADL, LAST_IRAP, Pps, ShortTermSet, Sps,
    short_term_set, within,
};

/// H.265 maximum decoded picture buffer capacity.
const MAX_LONG_TERM_PICS: usize = 16;

/// What of a picture's first slice header says which pictures it refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
    pub nal_type: u8,
    pub temporal_id: u8,
    pub pps_id: u8,
    /// B, P or I, as 0, 1 or 2.
    pub slice_type: u32,
    pub poc_lsb: u32,
    pub set: ShortTermSet,
    /// Which of the sequence's sets it is, none where it is coded here.
    pub set_index: Option<u32>,
    /// How many bits the set took, when coded here.
    pub set_bits: u32,
    /// Those it keeps for long: POC, in full where it says, and whether it may
    /// refer to them.
    pub long_term: Vec<LongTerm>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongTerm {
    pub poc_lsb: u32,
    pub used: bool,
    /// Added to tell it from others of the same low bits.
    pub msb_cycle: Option<u32>,
}

impl SliceHeader {
    pub fn is_idr(&self) -> bool {
        matches!(self.nal_type, IDR_W_RADL | IDR_N_LP)
    }

    pub fn is_irap(&self) -> bool {
        (FIRST_IRAP..=LAST_IRAP).contains(&self.nal_type)
    }

    /// Whether later pictures of its layer may refer to it.
    pub fn is_reference(&self) -> bool {
        // Those of even type below 16 are sub-layer non-reference.
        self.nal_type >= FIRST_IRAP || self.nal_type % 2 == 1
    }

    /// Whether this picture's POC counts from zero and refers to nothing before
    /// it: an IDR, or a picture that starts decoding.
    pub fn starts_sequence(&self, first: bool) -> bool {
        self.is_idr() || (first && self.nal_type == CRA)
    }
}

/// The first slice header of a picture's slice `unit`.
///
/// # Errors
/// When it is cut short, or refers to a set never told.
pub fn parse_slice(
    unit: &[u8],
    pps_of: impl Fn(u32) -> Option<(Pps, Sps)>,
) -> Result<SliceHeader, H265Error> {
    let short = H265Error::Short("slice header");
    let first = *unit.first().ok_or_else(|| short.clone())?;
    let second = *unit.get(1).ok_or_else(|| short.clone())?;
    let nal_type = (first >> 1) & 0x3f;
    let temporal_id = (second & 7).saturating_sub(1);
    // Far more than a header takes, where a picture's own bytes may not be
    // unescaped whole for it.
    let head = &unit[2..unit.len().min(2 + 512)];
    let rbsp = unescape(head);
    let mut bits = Bits::new(&rbsp);
    read_slice(&mut bits, nal_type, temporal_id, pps_of)?.ok_or(short)
}

/// The quantizer a picture's first slice `unit` starts from, coded with `pps`
/// and `sps`: none where its header cannot be read that far, as with weighted
/// prediction, which is never written here.
pub fn slice_quantizer(unit: &[u8], pps: &Pps, sps: &Sps) -> Option<i32> {
    const B: u32 = 0;
    const P: u32 = 1;
    let (&first, &second) = (unit.first()?, unit.get(1)?);
    let nal_type = (first >> 1) & 0x3f;
    let temporal_id = (second & 7).saturating_sub(1);
    let rbsp = unescape(&unit[2..unit.len().min(2 + 512)]);
    let mut bits = Bits::new(&rbsp);
    let header = read_slice(&mut bits, nal_type, temporal_id, |_| {
        Some((pps.clone(), sps.clone()))
    })
    .ok()??;
    let temporal_mvp = !header.is_idr() && sps.temporal_mvp && bits.bit()? == 1;
    if sps.sao {
        bits.skip(if sps.chroma_format == 0 { 1 } else { 2 })?;
    }
    if matches!(header.slice_type, B | P) {
        let b = header.slice_type == B;
        let (mut l0, mut l1) = (
            u32::from(pps.ref_l0_default_minus1),
            u32::from(pps.ref_l1_default_minus1),
        );
        if bits.bit()? == 1 {
            l0 = bits.golomb()?;
            if b {
                l1 = bits.golomb()?;
            }
        }
        let used = |deltas: &[(i32, bool)]| deltas.iter().filter(|(_, used)| *used).count();
        let total = used(&header.set.before)
            + used(&header.set.after)
            + header.long_term.iter().filter(|kept| kept.used).count();
        if pps.lists_modification && total > 1 {
            let entry = (usize::BITS - (total - 1).leading_zeros()) as usize;
            for (count, read) in [(l0, true), (l1, b)] {
                if read && bits.bit()? == 1 {
                    bits.skip((count as usize).checked_add(1)?.checked_mul(entry)?)?;
                }
            }
        }
        if b {
            bits.bit()?;
        }
        if pps.cabac_init_present {
            bits.bit()?;
        }
        if temporal_mvp {
            let from_l0 = !b || bits.bit()? == 1;
            if (from_l0 && l0 > 0) || (!from_l0 && l1 > 0) {
                bits.golomb()?;
            }
        }
        if (pps.weighted_pred && !b) || (pps.weighted_bipred && b) {
            return None;
        }
        bits.golomb()?;
    }
    26_i32
        .checked_add(i32::from(pps.init_qp_minus26))?
        .checked_add(bits.signed_golomb()?)
}

fn read_slice(
    bits: &mut Bits<'_>,
    nal_type: u8,
    temporal_id: u8,
    pps_of: impl Fn(u32) -> Option<(Pps, Sps)>,
) -> Result<Option<SliceHeader>, H265Error> {
    let irap = (FIRST_IRAP..=LAST_IRAP).contains(&nal_type);
    get!(bits.bit());
    if irap {
        get!(bits.bit());
    }
    let pps_id = within(get!(bits.golomb()), 63, "slice_pic_parameter_set_id")?;
    let (pps, sps) = pps_of(pps_id).ok_or(H265Error::NoParameterSet(pps_id))?;
    get!(bits.skip(usize::from(pps.extra_slice_header_bits)));
    let slice_type = get!(bits.golomb());
    if pps.output_flag_present {
        get!(bits.bit());
    }
    let mut header = SliceHeader {
        nal_type,
        temporal_id,
        pps_id: pps_id as u8,
        slice_type,
        poc_lsb: 0,
        set: ShortTermSet::default(),
        set_index: None,
        set_bits: 0,
        long_term: Vec::new(),
    };
    if matches!(nal_type, IDR_W_RADL | IDR_N_LP) {
        return Ok(Some(header));
    }
    header.poc_lsb = get!(bits.read(u32::from(sps.log2_max_poc_lsb_minus4) + 4));
    let count = sps.short_term_sets.len();
    if get!(bits.bit()) == 0 {
        let from = bits.position();
        header.set = get!(short_term_set(bits, count, count, &sps.short_term_sets)?);
        header.set_bits = (bits.position() - from) as u32;
    } else {
        let index = if count > 1 {
            get!(bits.read(usize::BITS - (count - 1).leading_zeros()))
        } else {
            0
        };
        header.set = get!(sps.short_term_sets.get(index as usize)).clone();
        header.set_index = Some(index);
    }
    if sps.long_term_present {
        let in_sequence = sps.long_term_poc_lsb.len();
        let from_sequence = if in_sequence > 0 {
            get!(bits.golomb()) as usize
        } else {
            0
        };
        let coded = get!(bits.golomb()) as usize;
        let index_bits = if in_sequence > 1 {
            usize::BITS - (in_sequence - 1).leading_zeros()
        } else {
            0
        };
        let mut cycle = 0_u32;
        let total_long_term = from_sequence
            .checked_add(coded)
            .filter(|&total| total <= MAX_LONG_TERM_PICS)
            .ok_or(H265Error::OutOfRange("num_long_term_pics"))?;
        for at in 0..total_long_term {
            let (poc_lsb, used) = if at < from_sequence {
                let index = get!(bits.read(index_bits)) as usize;
                (
                    *get!(sps.long_term_poc_lsb.get(index)),
                    *get!(sps.long_term_used.get(index)),
                )
            } else {
                let lsb = get!(bits.read(u32::from(sps.log2_max_poc_lsb_minus4) + 4));
                (lsb, get!(bits.bit()) == 1)
            };
            // The cycles add up within each of the two lists (7-52).
            if at == 0 || at == from_sequence {
                cycle = 0;
            }
            let msb_cycle = if get!(bits.bit()) == 1 {
                cycle = cycle
                    .checked_add(get!(bits.golomb()))
                    .ok_or(H265Error::OutOfRange("delta_poc_msb_cycle_lt"))?;
                Some(cycle)
            } else {
                None
            };
            header.long_term.push(LongTerm {
                poc_lsb,
                used,
                msb_cycle,
            });
        }
    }
    Ok(Some(header))
}
