use std::collections::HashMap;

use meridian_media::planes::Colour;

use super::HeifError;
use crate::MAX_READ;

pub(super) const BRANDS: &[&[u8; 4]] = &[
    b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1", b"avif",
];
/// Caps total `iloc` extents parsed across all items so crafted headers with
/// zero-byte extent fields cannot amplify memory or CPU usage.
const MAX_ILOC_EXTENTS: usize = 16_384;
// Bounds container metadata tables so crafted headers cannot amplify CPU or memory.
const MAX_BOXES: usize = 65_536;
const MAX_ITEMS: usize = 16_384;
const MAX_PROPERTIES: usize = 4_096;
const MAX_ASSOCIATIONS: usize = 65_536;
pub(super) const MAX_ITEM_PROPERTIES: usize = 64;

#[derive(Clone, Copy)]
pub(super) struct Bx<'a> {
    pub(super) kind: [u8; 4],
    pub(super) body: &'a [u8],
}

pub(super) fn boxes(mut data: &[u8]) -> Result<Vec<Bx<'_>>, HeifError> {
    let mut found = Vec::new();
    while !data.is_empty() {
        if found.len() >= MAX_BOXES {
            return Err(HeifError::TooManyBoxes);
        }
        let mut reader = Reader::new(data);
        let size = u64::from(reader.u32()?);
        let kind = reader.fourcc()?;
        let size = match size {
            0 => data.len() as u64,
            1 => reader.u64()?,
            size => size,
        };
        let header = reader.at;
        let size = usize::try_from(size)
            .ok()
            .filter(|&size| size >= header && size <= data.len())
            .ok_or_else(|| HeifError::BoxPastEnd(name(kind)))?;
        found.push(Bx {
            kind,
            body: &data[header..size],
        });
        data = &data[size..];
    }
    Ok(found)
}

pub(super) fn name(kind: [u8; 4]) -> String {
    String::from_utf8_lossy(&kind).into_owned()
}

pub(super) struct Reader<'a> {
    data: &'a [u8],
    pub(super) at: usize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub(super) fn take(&mut self, length: usize) -> Result<&'a [u8], HeifError> {
        let end = self
            .at
            .checked_add(length)
            .filter(|&end| end <= self.data.len());
        let taken = end
            .map(|end| &self.data[self.at..end])
            .ok_or(HeifError::Truncated)?;
        self.at += length;
        Ok(taken)
    }

    pub(super) fn rest(&mut self) -> &'a [u8] {
        let rest = &self.data[self.at..];
        self.at = self.data.len();
        rest
    }

    pub(super) fn number(&mut self, bytes: usize) -> Result<u64, HeifError> {
        if bytes > 8 {
            return Err(HeifError::FieldSize(bytes));
        }
        let taken = self.take(bytes)?;
        Ok(taken
            .iter()
            .fold(0, |number, &byte| number << 8 | u64::from(byte)))
    }

    pub(super) fn u8(&mut self) -> Result<u8, HeifError> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn u16(&mut self) -> Result<u16, HeifError> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub(super) fn u32(&mut self) -> Result<u32, HeifError> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, HeifError> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    fn fourcc(&mut self) -> Result<[u8; 4], HeifError> {
        self.array()
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], HeifError> {
        let taken = self.take(N)?;
        Ok(taken.try_into().expect("taken as long as asked"))
    }

    fn id(&mut self, version: u8) -> Result<u32, HeifError> {
        if version == 0 {
            self.u16().map(u32::from)
        } else {
            self.u32()
        }
    }

    fn full(&mut self) -> Result<(u8, u32), HeifError> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0x00FF_FFFF))
    }
}

struct Location {
    in_meta: bool,
    extents: Vec<(u64, u64)>,
}

#[derive(Clone, Copy)]
pub(super) enum Property<'a> {
    Hevc(&'a [u8]),
    Av1(&'a [u8]),
    Auxiliary(&'a [u8]),
    Size(u32, u32),
    Turn(u8),
    Mirror(bool),
    Crop(Crop),
    Colours(Colour),
    Profile(&'a [u8]),
    Other,
}

#[derive(Clone, Copy)]
pub(super) struct Crop {
    pub(super) width: (u32, u32),
    pub(super) height: (u32, u32),
    pub(super) left: (i32, u32),
    pub(super) top: (i32, u32),
}

pub(super) struct Tile {
    pub(super) id: u32,
    pub(super) at: (u32, u32),
}

pub(super) struct File<'a> {
    data: &'a [u8],
    pub(super) primary: u32,
    pub(super) kinds: HashMap<u32, [u8; 4]>,
    locations: HashMap<u32, Location>,
    pub(super) tiles: HashMap<u32, Vec<u32>>,
    pub(super) auxiliary: Vec<(u32, Vec<u32>)>,
    pub(super) premultiplied: Vec<(u32, Vec<u32>)>,
    properties: Vec<Property<'a>>,
    associated: HashMap<u32, Vec<usize>>,
    own_data: &'a [u8],
}

impl<'a> File<'a> {
    pub(super) fn read(data: &'a [u8]) -> Result<Self, HeifError> {
        let meta = boxes(data)?
            .into_iter()
            .find(|found| found.kind == *b"meta")
            .ok_or(HeifError::NoMeta)?;
        let mut reader = Reader::new(meta.body);
        reader.full()?;
        let mut file = Self {
            data,
            primary: 0,
            kinds: HashMap::new(),
            locations: HashMap::new(),
            tiles: HashMap::new(),
            auxiliary: Vec::new(),
            premultiplied: Vec::new(),
            properties: Vec::new(),
            associated: HashMap::new(),
            own_data: &[],
        };
        let mut primary = None;
        for found in boxes(reader.rest())? {
            let mut reader = Reader::new(found.body);
            match &found.kind {
                b"pitm" => {
                    let (version, _) = reader.full()?;
                    primary = Some(reader.id(version)?);
                }
                b"iinf" => file.read_infos(&mut reader)?,
                b"iloc" => file.read_locations(&mut reader)?,
                b"iref" => file.read_references(&mut reader)?,
                b"iprp" => file.read_properties(found.body)?,
                b"idat" => file.own_data = found.body,
                _ => {}
            }
        }
        file.primary = primary.ok_or(HeifError::NoPrimary)?;
        Ok(file)
    }

    fn read_infos(&mut self, reader: &mut Reader<'a>) -> Result<(), HeifError> {
        let (version, _) = reader.full()?;
        if version == 0 {
            reader.u16()?;
        } else {
            reader.u32()?;
        }
        for info in boxes(reader.rest())? {
            let mut reader = Reader::new(info.body);
            let (version, _) = reader.full()?;
            if info.kind != *b"infe" || version < 2 {
                continue;
            }
            let id = if version == 2 {
                u32::from(reader.u16()?)
            } else {
                reader.u32()?
            };
            reader.u16()?;
            if !self.kinds.contains_key(&id) && self.kinds.len() >= MAX_ITEMS {
                return Err(HeifError::TooManyItems);
            }
            self.kinds.insert(id, reader.fourcc()?);
        }
        Ok(())
    }

    fn read_locations(&mut self, reader: &mut Reader<'a>) -> Result<(), HeifError> {
        let (version, _) = reader.full()?;
        let sizes = reader.u16()?;
        let nibble = |shift: u16| usize::from(sizes >> shift & 0xF);
        let (offset_size, length_size, base_size) = (nibble(12), nibble(8), nibble(4));
        let index_size = if version == 0 { 0 } else { nibble(0) };
        if let Some(&size) = [offset_size, length_size, base_size, index_size]
            .iter()
            .find(|size| ![0, 4, 8].contains(*size))
        {
            return Err(HeifError::FieldSize(size));
        }
        let count = if version < 2 {
            u32::from(reader.u16()?)
        } else {
            reader.u32()?
        };
        let mut total_extents = 0_usize;
        for seen in 0..count {
            let id = if version < 2 {
                u32::from(reader.u16()?)
            } else {
                reader.u32()?
            };
            let method = if version == 0 { 0 } else { reader.u16()? & 0xF };
            reader.u16()?;
            let base = reader.number(base_size)?;
            let extent_count = usize::from(reader.u16()?);
            if length_size == 0 && extent_count > 1 {
                return Err(HeifError::ZeroLengthExtents);
            }
            total_extents = total_extents
                .checked_add(extent_count)
                .filter(|&total| total <= MAX_ILOC_EXTENTS)
                .ok_or(HeifError::TooManyExtents)?;
            if usize::try_from(seen).ok().is_none_or(|n| n >= MAX_ITEMS) {
                return Err(HeifError::TooManyItems);
            }
            let mut extents = Vec::with_capacity(extent_count);
            for _ in 0..extent_count {
                reader.number(index_size)?;
                let offset = reader.number(offset_size)?;
                let length = reader.number(length_size)?;
                let offset = base.checked_add(offset).ok_or(HeifError::OffsetOverflow)?;
                extents.push((offset, length));
            }
            // Items made of other items' bytes are no pictures read here.
            if method < 2 {
                if !self.locations.contains_key(&id) && self.locations.len() >= MAX_ITEMS {
                    return Err(HeifError::TooManyItems);
                }
                self.locations.insert(
                    id,
                    Location {
                        in_meta: method == 1,
                        extents,
                    },
                );
            }
        }
        Ok(())
    }

    fn read_references(&mut self, reader: &mut Reader<'a>) -> Result<(), HeifError> {
        let (version, _) = reader.full()?;
        for reference in boxes(reader.rest())? {
            let mut reader = Reader::new(reference.body);
            let from = reader.id(version)?;
            let count = reader.u16()?;
            if usize::from(count) > MAX_ITEMS {
                return Err(HeifError::TooManyItems);
            }
            let to = (0..count)
                .map(|_| reader.id(version))
                .collect::<Result<Vec<_>, _>>()?;
            match &reference.kind {
                b"dimg" => {
                    if !self.tiles.contains_key(&from) && self.tiles.len() >= MAX_ITEMS {
                        return Err(HeifError::TooManyItems);
                    }
                    self.tiles.insert(from, to);
                }
                b"auxl" => {
                    if self.auxiliary.len() >= MAX_ITEMS {
                        return Err(HeifError::TooManyItems);
                    }
                    self.auxiliary.push((from, to));
                }
                b"prem" => {
                    if self.premultiplied.len() >= MAX_ITEMS {
                        return Err(HeifError::TooManyItems);
                    }
                    self.premultiplied.push((from, to));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn read_properties(&mut self, body: &'a [u8]) -> Result<(), HeifError> {
        for found in boxes(body)? {
            match &found.kind {
                b"ipco" => {
                    for property in boxes(found.body)? {
                        if self.properties.len() >= MAX_PROPERTIES {
                            return Err(HeifError::TooManyProperties);
                        }
                        self.properties.push(property_of(property)?);
                    }
                }
                b"ipma" => self.read_associations(&mut Reader::new(found.body))?,
                _ => {}
            }
        }
        Ok(())
    }

    fn read_associations(&mut self, reader: &mut Reader<'a>) -> Result<(), HeifError> {
        let (version, flags) = reader.full()?;
        let entry_count = reader.u32()?;
        if usize::try_from(entry_count)
            .ok()
            .is_none_or(|entries| entries > MAX_ITEMS)
        {
            return Err(HeifError::TooManyItems);
        }
        let mut total_associations: usize = self.associated.values().map(Vec::len).sum();
        for _ in 0..entry_count {
            let id = reader.id(version)?;
            let assoc_count = usize::from(reader.u8()?);
            let mut places = Vec::with_capacity(assoc_count.min(MAX_ITEM_PROPERTIES));
            for _ in 0..assoc_count {
                let index = if flags & 1 == 0 {
                    usize::from(reader.u8()? & 0x7F)
                } else {
                    usize::from(reader.u16()? & 0x7FFF)
                };
                // Index 0 says no property.
                if let Some(place) = index.checked_sub(1) {
                    places.push(place);
                }
            }
            if places.is_empty() {
                continue;
            }
            total_associations = total_associations
                .checked_add(places.len())
                .filter(|&total| total <= MAX_ASSOCIATIONS)
                .ok_or(HeifError::TooManyProperties)?;
            if !self.associated.contains_key(&id) && self.associated.len() >= MAX_ITEMS {
                return Err(HeifError::TooManyItems);
            }
            let entry = self.associated.entry(id).or_default();
            if entry
                .len()
                .checked_add(places.len())
                .is_none_or(|len| len > MAX_ITEM_PROPERTIES)
            {
                return Err(HeifError::TooManyProperties);
            }
            entry.extend(places);
        }
        Ok(())
    }

    pub(super) fn properties_of(&self, id: u32) -> impl Iterator<Item = Property<'a>> + '_ {
        (self.associated.get(&id).into_iter().flatten())
            .filter_map(|&place| self.properties.get(place).copied())
    }

    pub(super) fn bytes(&self, id: u32) -> Result<Vec<u8>, HeifError> {
        let location = self.locations.get(&id).ok_or(HeifError::NoLocation(id))?;
        let from = if location.in_meta {
            self.own_data
        } else {
            self.data
        };
        let limit = from
            .len()
            .min(usize::try_from(MAX_READ).unwrap_or(usize::MAX));
        let mut bytes = Vec::new();
        for &(offset, length) in &location.extents {
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            // A length of 0 runs to the end.
            let end = match length {
                0 => Some(from.len()),
                length => usize::try_from(length)
                    .ok()
                    .and_then(|length| start.checked_add(length)),
            };
            let extent = end
                .filter(|&end| start <= end && end <= from.len())
                .map(|end| &from[start..end])
                .ok_or(HeifError::PastEnd(id))?;
            if bytes
                .len()
                .checked_add(extent.len())
                .is_none_or(|total| total > limit)
            {
                return Err(HeifError::Bytes(
                    (bytes.len() as u64).saturating_add(extent.len() as u64),
                ));
            }
            bytes.extend_from_slice(extent);
        }
        Ok(bytes)
    }
}

fn property_of(found: Bx<'_>) -> Result<Property<'_>, HeifError> {
    let mut reader = Reader::new(found.body);
    Ok(match &found.kind {
        b"hvcC" => Property::Hevc(found.body),
        b"av1C" => Property::Av1(found.body),
        b"auxC" => {
            reader.full()?;
            let urn = reader.rest();
            Property::Auxiliary(urn.split(|&byte| byte == 0).next().unwrap_or(urn))
        }
        b"ispe" => {
            reader.full()?;
            Property::Size(reader.u32()?, reader.u32()?)
        }
        b"irot" => Property::Turn(reader.u8()? & 3),
        b"imir" => Property::Mirror(reader.u8()? & 1 == 0),
        b"clap" => {
            let mut fraction = || Ok::<_, HeifError>((reader.u32()?, reader.u32()?));
            let (width, height) = (fraction()?, fraction()?);
            let (left, top) = (fraction()?, fraction()?);
            Property::Crop(Crop {
                width,
                height,
                left: (left.0.cast_signed(), left.1),
                top: (top.0.cast_signed(), top.1),
            })
        }
        b"colr" => match &reader.fourcc()? {
            b"nclx" => {
                let primaries = reader.u16()?;
                let transfer = reader.u16()?;
                let matrix = reader.u16()?;
                let full_range = reader.u8()? & 0x80 != 0;
                let number = |number: u16| u8::try_from(number).unwrap_or(2);
                Property::Colours(Colour {
                    primaries: number(primaries),
                    transfer: number(transfer),
                    matrix: number(matrix),
                    full_range,
                })
            }
            b"prof" | b"rICC" => Property::Profile(reader.rest()),
            _ => Property::Other,
        },
        _ => Property::Other,
    })
}
