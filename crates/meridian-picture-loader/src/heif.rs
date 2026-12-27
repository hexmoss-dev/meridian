//! HEIF pictures, HEIC and AVIF: the boxes that say which coded pictures
//! make the one shown, how they are laid out, turned and colored, which
//! say how clear it is, and their H.265 decoded through libde265 and AV1
//! through dav1d.

mod boxes;
mod colour;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use meridian_media::{
    dav1d::{Dav1d, Dav1dError},
    de265::{De265, De265Error},
    planes::{Colour, Planes},
};

use self::boxes::{BRANDS, Crop, File, Property, Reader, Tile, boxes, name};
pub(crate) use self::colour::from_profile;
use crate::{MAX_DECODED, Picture};

// 4,096 tiles covers up to 64x64 grid photos while preventing 256x256
// codec-instantiation amplification from tiny crafted files.
const MAX_GRID_TILES: u32 = 4096;

/// Why a HEIF file was not read or decoded.
#[derive(Debug, thiserror::Error)]
pub enum HeifError {
    #[error("the {0} box runs past its end")]
    BoxPastEnd(String),
    #[error("a box ends early")]
    Truncated,
    #[error("no meta box")]
    NoMeta,
    #[error("no primary picture")]
    NoPrimary,
    #[error("an item's place is out of reach")]
    OffsetOverflow,
    #[error("item {0} is nowhere")]
    NoLocation(u32),
    #[error("item {0} runs past the file's end")]
    PastEnd(u32),
    #[error("a picture of {width}x{height} with an alpha of {alpha_width}x{alpha_height}")]
    AlphaSize {
        width: u32,
        height: u32,
        alpha_width: u32,
        alpha_height: u32,
    },
    #[error("a picture made as {0}")]
    Kind(String),
    #[error("item {0} is no picture")]
    NotPicture(u32),
    #[error("{width}x{height} pixels")]
    Size { width: u32, height: u32 },
    #[error("item {0} has no size")]
    NoSize(u32),
    #[error("a grid too wide")]
    GridWidth,
    #[error("a grid too high")]
    GridHeight,
    #[error("a grid of {columns}x{rows} exceeds the tile limit")]
    TooManyGridTiles { columns: u32, rows: u32 },
    #[error("a grid of {columns}x{rows} made of {count} pictures")]
    GridCount {
        columns: u32,
        rows: u32,
        count: usize,
    },
    #[error("a unit too long")]
    UnitLength,
    #[error("item {0} decoded to no picture")]
    NoDecodedPicture(u32),
    #[error("item {0} is no picture coded as it says")]
    Coding(u32),
    #[error("{0} bytes")]
    Bytes(u64),
    #[error("{0} bits a sample")]
    Depth(u8),
    #[error("a number {0} bytes long")]
    FieldSize(usize),
    #[error("too many boxes")]
    TooManyBoxes,
    #[error("too many items")]
    TooManyItems,
    #[error("too many properties")]
    TooManyProperties,
    #[error("too many item extents")]
    TooManyExtents,
    #[error("multiple item extents with zero length size")]
    ZeroLengthExtents,
    #[error(transparent)]
    De265(#[from] De265Error),
    #[error(transparent)]
    Dav1d(#[from] Dav1dError),
}

/// Whether `data` is a HEIF file, by the brands its first box names.
pub fn is_heif(data: &[u8]) -> bool {
    let Some(ftyp) = boxes(data).ok().and_then(|boxes| boxes.first().copied()) else {
        return false;
    };
    ftyp.kind == *b"ftyp"
        && (ftyp.body.as_chunks::<4>().0.iter())
            .enumerate()
            .any(|(at, brand)| at != 1 && BRANDS.contains(&brand))
}

/// Why decoding a HEIF file failed at the container or codec stage.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("not read: {0}")]
    Read(HeifError),
    #[error("not decoded: {0}")]
    Decode(HeifError),
}

/// The primary picture of the HEIF file `data`, upright, in sRGB, its
/// pictures decoded on as many as `threads` threads.
pub fn decode(data: &[u8], threads: usize) -> Result<Picture, DecodeError> {
    let file = File::read(data).map_err(DecodeError::Read)?;
    file.primary(threads).map_err(DecodeError::Decode)
}

impl File<'_> {
    fn primary(&self, threads: usize) -> Result<Picture, HeifError> {
        let id = self.primary;
        let (width, height, tiles) = self.layout(id)?;
        // A grid's colors are said of it, else of its pictures.
        let signalled = |of: u32| {
            self.properties_of(of).find_map(|property| match property {
                Property::Colours(signalled) => Some(signalled),
                _ => None,
            })
        };
        let profile = |of: u32| {
            self.properties_of(of).find_map(|property| match property {
                Property::Profile(profile) => Some(profile),
                _ => None,
            })
        };
        let first = tiles.first().map_or(id, |tile| tile.id);
        let colours = signalled(id).or_else(|| signalled(first));
        let profile = profile(id).or_else(|| profile(first));
        let mut picture = self.painted(&tiles, colours, blank((width, height))?, threads)?;
        if let Some(alpha) = self.alpha_of(id) {
            let (alpha_width, alpha_height, alpha_tiles) = self.layout(alpha)?;
            if (alpha_width, alpha_height) != (width, height) {
                return Err(HeifError::AlphaSize {
                    width,
                    height,
                    alpha_width,
                    alpha_height,
                });
            }
            let first = alpha_tiles.first().map_or(alpha, |tile| tile.id);
            let range = signalled(alpha).or_else(|| signalled(first));
            let clear = self.painted(&alpha_tiles, range, blank((width, height))?, threads)?;
            for (pixel, grey) in picture
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(clear.pixels.as_chunks::<4>().0.iter())
            {
                pixel[3] = grey[0];
            }
            if self
                .premultiplied
                .iter()
                .any(|(colours, by)| *colours == id && by.contains(&alpha))
            {
                straightened(&mut picture);
            }
        }
        if let Some(profile) = profile {
            colour::from_profile(&mut picture, profile);
        } else if let Some(colours) = colours {
            colour::from_signalled(&mut picture, colours);
        }
        self.apply_transforms(id, picture)
    }

    fn apply_transforms(&self, id: u32, mut picture: Picture) -> Result<Picture, HeifError> {
        let mut count = 0_usize;
        let mut turned_once = false;
        let mut mirrored_once = false;
        for property in self.properties_of(id) {
            count += 1;
            if count > boxes::MAX_ITEM_PROPERTIES {
                return Err(HeifError::TooManyProperties);
            }
            picture = match property {
                Property::Crop(crop) => cropped(picture, crop),
                Property::Turn(quarters) => {
                    if turned_once {
                        return Err(HeifError::TooManyProperties);
                    }
                    turned_once = true;
                    turned(picture, quarters)
                }
                Property::Mirror(top_to_bottom) => {
                    if mirrored_once {
                        return Err(HeifError::TooManyProperties);
                    }
                    mirrored_once = true;
                    mirrored(picture, top_to_bottom)
                }
                _ => picture,
            };
        }
        Ok(picture)
    }

    fn layout(&self, id: u32) -> Result<(u32, u32, Vec<Tile>), HeifError> {
        let (width, height, tiles) = match self.kinds.get(&id) {
            Some(b"hvc1" | b"av01") => {
                let (width, height) = self.size(id)?;
                (width, height, vec![Tile { id, at: (0, 0) }])
            }
            Some(b"grid") => self.grid(id)?,
            Some(kind) => return Err(HeifError::Kind(name(*kind))),
            None => return Err(HeifError::NotPicture(id)),
        };
        decoded_bytes(width, height)?;
        Ok((width, height, tiles))
    }

    fn alpha_of(&self, id: u32) -> Option<u32> {
        const ALPHA: [&[u8]; 2] = [
            b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha",
            b"urn:mpeg:hevc:2015:auxid:1",
        ];
        self.auxiliary
            .iter()
            .filter(|(_, of)| of.contains(&id))
            .map(|&(auxiliary, _)| auxiliary)
            .find(|&auxiliary| {
                self.properties_of(auxiliary).any(
                    |property| matches!(property, Property::Auxiliary(urn) if ALPHA.contains(&urn)),
                )
            })
    }

    fn size(&self, id: u32) -> Result<(u32, u32), HeifError> {
        self.properties_of(id)
            .find_map(|property| match property {
                Property::Size(width, height) => Some((width, height)),
                _ => None,
            })
            .ok_or(HeifError::NoSize(id))
    }

    fn grid(&self, id: u32) -> Result<(u32, u32, Vec<Tile>), HeifError> {
        let bytes = self.bytes(id)?;
        let mut reader = Reader::new(&bytes);
        reader.u8()?;
        let long = reader.u8()? & 1 == 1;
        let rows = u32::from(reader.u8()?) + 1;
        let columns = u32::from(reader.u8()?) + 1;
        if rows.saturating_mul(columns) > MAX_GRID_TILES {
            return Err(HeifError::TooManyGridTiles { columns, rows });
        }
        let side = if long { 4 } else { 2 };
        let width = u32::try_from(reader.number(side)?).map_err(|_| HeifError::GridWidth)?;
        let height = u32::try_from(reader.number(side)?).map_err(|_| HeifError::GridHeight)?;
        decoded_bytes(width, height)?;
        let tiles = self.tiles.get(&id).map_or(&[][..], Vec::as_slice);
        if tiles.len() != (rows * columns) as usize {
            return Err(HeifError::GridCount {
                columns,
                rows,
                count: tiles.len(),
            });
        }
        let (tile_width, tile_height) = self.size(tiles[0])?;
        if tile_width == 0 || tile_height == 0 {
            return Err(HeifError::Size {
                width: tile_width,
                height: tile_height,
            });
        }
        let placed = (tiles.iter().enumerate())
            .map(|(at, &tile)| {
                let at = at as u32;
                let x = (at % columns)
                    .checked_mul(tile_width)
                    .filter(|&x| x < width)
                    .ok_or(HeifError::GridWidth)?;
                let y = (at / columns)
                    .checked_mul(tile_height)
                    .filter(|&y| y < height)
                    .ok_or(HeifError::GridHeight)?;
                Ok(Tile {
                    id: tile,
                    at: (x, y),
                })
            })
            .collect::<Result<Vec<_>, HeifError>>()?;
        let mut unique_pixels = 0_u64;
        let mut seen = HashSet::<u32>::new();
        for &tile_id in tiles {
            if !seen.insert(tile_id) {
                continue;
            }
            let (tw, th) = self.size(tile_id)?;
            if tw == 0 || th == 0 {
                return Err(HeifError::Size {
                    width: tw,
                    height: th,
                });
            }
            let pixels = u64::from(tw)
                .checked_mul(u64::from(th))
                .ok_or(HeifError::Size {
                    width: tw,
                    height: th,
                })?;
            unique_pixels = unique_pixels
                .checked_add(pixels)
                .filter(|&total| total <= MAX_DECODED / 4)
                .ok_or(HeifError::Size { width, height })?;
        }
        Ok((width, height, placed))
    }

    fn painted(
        &self,
        tiles: &[Tile],
        signalled: Option<Colour>,
        mut picture: Picture,
        threads: usize,
    ) -> Result<Picture, HeifError> {
        let size = (picture.width, picture.height);
        let mut unique_index = HashMap::<u32, usize>::new();
        let mut unique: Vec<(u32, (u32, u32))> = Vec::new();
        for tile in tiles {
            let room = (
                size.0.saturating_sub(tile.at.0),
                size.1.saturating_sub(tile.at.1),
            );
            if let Some(&idx) = unique_index.get(&tile.id) {
                let entry = &mut unique[idx].1;
                entry.0 = entry.0.max(room.0);
                entry.1 = entry.1.max(room.1);
            } else {
                unique_index.insert(tile.id, unique.len());
                unique.push((tile.id, room));
            }
        }
        // A picture alone decodes on every thread where its decoder can.
        let each = (threads / unique.len().max(1)).max(1);
        let next = AtomicUsize::new(0);
        let decoded = Mutex::new(HashMap::<u32, Picture>::with_capacity(unique.len()));
        let decode_unique = || -> Result<(), HeifError> {
            while let Some(&(id, room)) = unique.get(next.fetch_add(1, Ordering::Relaxed)) {
                let piece = self.piece(id, room, signalled, each).inspect_err(|_| {
                    next.store(unique.len(), Ordering::Relaxed);
                })?;
                let mut decoded = decoded.lock().unwrap_or_else(PoisonError::into_inner);
                decoded.insert(id, piece);
            }
            Ok(())
        };
        std::thread::scope(|scope| {
            // A thread that cannot be started leaves its pictures to the
            // others.
            let helpers: Vec<_> = (1..threads.min(unique.len()))
                .filter_map(|_| {
                    std::thread::Builder::new()
                        .spawn_scoped(scope, decode_unique)
                        .ok()
                })
                .collect();
            let result = decode_unique();
            helpers
                .into_iter()
                .map(|helper| {
                    helper
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .fold(result, Result::and)
        })?;
        let decoded = decoded.into_inner().unwrap_or_else(PoisonError::into_inner);
        for tile in tiles {
            if let Some(piece) = decoded.get(&tile.id) {
                pasted(&mut picture, piece, tile.at);
            }
        }
        Ok(picture)
    }

    fn piece(
        &self,
        id: u32,
        room: (u32, u32),
        signalled: Option<Colour>,
        threads: usize,
    ) -> Result<Picture, HeifError> {
        let coding = self
            .properties_of(id)
            .find(|property| matches!(property, Property::Hevc(_) | Property::Av1(_)));
        let bytes = self.bytes(id)?;
        let max_pixels = self.item_pixel_limit(id);
        match (self.kinds.get(&id), coding) {
            (Some(b"hvc1"), Some(Property::Hevc(coding))) => {
                let (length_size, sets) = parameter_sets(coding)?;
                let mut units = Vec::new();
                let mut reader = Reader::new(&bytes);
                while reader.at < bytes.len() {
                    let length = usize::try_from(reader.number(length_size)?)
                        .map_err(|_| HeifError::UnitLength)?;
                    units.push(reader.take(length)?);
                }
                for unit in sets.iter().chain(units.iter()) {
                    check_hevc_sps(unit, id, max_pixels)?;
                }
                let mut decoder = De265::new()?;
                for set in sets {
                    decoder.push(set)?;
                }
                for unit in units {
                    decoder.push(unit)?;
                }
                decoder.flush()?;
                let frame = decoder.picture()?.ok_or(HeifError::NoDecodedPicture(id))?;
                cut(&frame.planes(), signalled, room)
            }
            (Some(b"av01"), Some(Property::Av1(coding))) => {
                // The OBUs after the first four bytes, a sequence header
                // where there is one, go before the picture's own.
                let mut coded = coding.get(4..).unwrap_or_default().to_vec();
                coded.extend_from_slice(&bytes);
                let mut decoder = Dav1d::with_limit(threads, max_pixels)?;
                let frame = decoder.decode(&coded)?;
                cut(&frame.planes(), signalled, room)
            }
            _ => Err(HeifError::Coding(id)),
        }
    }

    fn item_pixel_limit(&self, id: u32) -> u32 {
        let cap = MAX_DECODED / 4;
        let pixels = self
            .size(id)
            .ok()
            .and_then(|(w, h)| {
                u64::from(w.saturating_add(64)).checked_mul(u64::from(h.saturating_add(64)))
            })
            .map_or(cap, |budget| budget.min(cap));
        u32::try_from(pixels).unwrap_or(u32::MAX)
    }
}

fn check_hevc_sps(unit: &[u8], item: u32, max_pixels: u32) -> Result<(), HeifError> {
    if unit.len() < 2 {
        return Ok(());
    }
    let nal_type = (unit[0] >> 1) & 0x3F;
    if nal_type != meridian_media::h265::SPS {
        return Ok(());
    }
    let (width, height) =
        meridian_media::h265::sps_size(unit).map_err(|_| HeifError::Coding(item))?;
    let pixels = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || pixels > u64::from(max_pixels) {
        return Err(HeifError::Size { width, height });
    }
    Ok(())
}

fn cut(
    decoded: &Planes<'_>,
    signalled: Option<Colour>,
    room: (u32, u32),
) -> Result<Picture, HeifError> {
    let width = decoded.luma.width.min(room.0);
    let height = decoded.luma.height.min(room.1);
    let mut piece = Picture {
        width,
        height,
        pixels: vec![0; width as usize * height as usize * 4],
    };
    colour::paint(decoded, signalled, &mut piece, (0, 0))?;
    Ok(piece)
}

fn decoded_bytes(width: u32, height: u32) -> Result<usize, HeifError> {
    if width == 0 || height == 0 {
        return Err(HeifError::Size { width, height });
    }
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|&bytes| bytes <= MAX_DECODED)
        .ok_or(HeifError::Size { width, height })?;
    usize::try_from(bytes).map_err(|_| HeifError::Bytes(bytes))
}

fn blank((width, height): (u32, u32)) -> Result<Picture, HeifError> {
    Ok(Picture {
        width,
        height,
        pixels: vec![0; decoded_bytes(width, height)?],
    })
}

fn straightened(picture: &mut Picture) {
    for pixel in picture.pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            if let Some(straight) = (u16::from(*channel) * 255 + alpha / 2).checked_div(alpha) {
                *channel = u8::try_from(straight).unwrap_or(u8::MAX);
            }
        }
    }
}

fn pasted(picture: &mut Picture, piece: &Picture, at: (u32, u32)) {
    let copy_w = piece.width.min(picture.width.saturating_sub(at.0)) as usize;
    let copy_h = piece.height.min(picture.height.saturating_sub(at.1)) as usize;
    if copy_w == 0 || copy_h == 0 {
        return;
    }
    let src_stride = piece.width as usize * 4;
    let dst_stride = picture.width as usize * 4;
    let copy_bytes = copy_w * 4;
    for (y, line) in piece
        .pixels
        .chunks_exact(src_stride)
        .take(copy_h)
        .enumerate()
    {
        let start = (at.1 as usize + y) * dst_stride + at.0 as usize * 4;
        picture.pixels[start..start + copy_bytes].copy_from_slice(&line[..copy_bytes]);
    }
}

fn parameter_sets(coding: &[u8]) -> Result<(usize, Vec<&[u8]>), HeifError> {
    let mut reader = Reader::new(coding);
    reader.take(21)?;
    let length_size = usize::from(reader.u8()? & 3) + 1;
    let mut sets = Vec::new();
    for _ in 0..reader.u8()? {
        reader.u8()?;
        for _ in 0..reader.u16()? {
            let length = usize::from(reader.u16()?);
            sets.push(reader.take(length)?);
        }
    }
    Ok((length_size, sets))
}

fn cropped(picture: Picture, crop: Crop) -> Picture {
    let fraction = |(top, bottom): (i64, u32)| {
        if bottom == 0 {
            None
        } else {
            Some(top as f64 / f64::from(bottom))
        }
    };
    let (full_width, full_height) = (f64::from(picture.width), f64::from(picture.height));
    let (Some(width), Some(height), Some(left), Some(top)) = (
        fraction((i64::from(crop.width.0), crop.width.1)),
        fraction((i64::from(crop.height.0), crop.height.1)),
        fraction((i64::from(crop.left.0), crop.left.1)),
        fraction((i64::from(crop.top.0), crop.top.1)),
    ) else {
        return picture;
    };
    let width = width.round().clamp(1.0, full_width);
    let height = height.round().clamp(1.0, full_height);
    let left = (left + (full_width - width) / 2.0)
        .round()
        .clamp(0.0, full_width - width);
    let top = (top + (full_height - height) / 2.0)
        .round()
        .clamp(0.0, full_height - height);
    let (width, height, left, top) = (width as u32, height as u32, left as u32, top as u32);
    if (width, height) == (picture.width, picture.height) {
        return picture;
    }
    let row = picture.width as usize * 4;
    let pixels = (0..height as usize)
        .flat_map(|y| {
            let start = (top as usize + y) * row + left as usize * 4;
            picture.pixels[start..start + width as usize * 4]
                .iter()
                .copied()
        })
        .collect();
    Picture {
        width,
        height,
        pixels,
    }
}

fn turned(picture: Picture, quarters: u8) -> Picture {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let from = |x: usize, y: usize| {
        let at = (y * width + x) * 4;
        &picture.pixels[at..at + 4]
    };
    let (to_width, to_height) = match quarters {
        1 | 3 => (height, width),
        2 => (width, height),
        _ => return picture,
    };
    let mut pixels = Vec::with_capacity(picture.pixels.len());
    for y in 0..to_height {
        for x in 0..to_width {
            pixels.extend_from_slice(match quarters {
                1 => from(width - 1 - y, x),
                2 => from(width - 1 - x, height - 1 - y),
                _ => from(y, height - 1 - x),
            });
        }
    }
    Picture {
        width: to_width as u32,
        height: to_height as u32,
        pixels,
    }
}

fn mirrored(mut picture: Picture, top_to_bottom: bool) -> Picture {
    let row = picture.width as usize * 4;
    if top_to_bottom {
        let rows: Vec<&[u8]> = picture.pixels.chunks_exact(row).rev().collect();
        picture.pixels = rows.concat();
    } else {
        for line in picture.pixels.chunks_exact_mut(row) {
            let pixels: Vec<[u8; 4]> = line.as_chunks::<4>().0.iter().rev().copied().collect();
            line.copy_from_slice(pixels.as_flattened());
        }
    }
    picture
}

#[cfg(test)]
mod tests;
