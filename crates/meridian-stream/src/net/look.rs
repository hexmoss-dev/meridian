//! What the pointer looks like on its way to the client: told once for each
//! look, packed, since most of a pointer's picture is nothing at all.

use super::wire::Message;

/// What fits a datagram within the 1280-byte minimum MTU with headers and sealing.
const PART: usize = 1100;
const PIXEL: usize = 4;
const MAX_SIDE: u16 = 1024;

/// A picture of the pointer in 32-bit pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub width: u16,
    pub height: u16,
    pub hotspot: (u16, u16),
    pub pixels: Vec<u8>,
}

impl Look {
    /// What tells this look from another.
    pub fn id(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut add = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        add(&self.width.to_le_bytes());
        add(&self.height.to_le_bytes());
        add(&self.hotspot.0.to_le_bytes());
        add(&self.hotspot.1.to_le_bytes());
        add(&self.pixels);
        hash
    }

    /// The messages that tell it.
    pub fn messages(&self) -> Vec<Message> {
        let packed = pack(&self.pixels);
        let look = self.id();
        let parts: Vec<&[u8]> = packed.chunks(PART).collect();
        parts
            .iter()
            .enumerate()
            .map(|(at, bytes)| Message::Shape {
                look,
                width: self.width,
                height: self.height,
                hotspot: self.hotspot,
                last: at + 1 == parts.len(),
                bytes: bytes.to_vec(),
            })
            .collect()
    }
}

fn pack(pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunks = pixels.as_chunks::<PIXEL>().0.iter().peekable();
    while let Some(pixel) = chunks.next() {
        let mut run: u16 = 1;
        while run < u16::MAX && chunks.peek() == Some(&pixel) {
            chunks.next();
            run += 1;
        }
        out.extend_from_slice(&run.to_le_bytes());
        out.extend_from_slice(pixel);
    }
    out
}

fn unpack(packed: &[u8], expected: usize) -> Option<Vec<u8>> {
    let (chunks, remainder) = packed.as_chunks::<{ 2 + PIXEL }>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(expected);
    for run in chunks {
        let count = usize::from(u16::from_le_bytes([run[0], run[1]]));
        if out.len() + count * PIXEL > expected {
            return None;
        }
        for _ in 0..count {
            out.extend_from_slice(&run[2..]);
        }
    }
    (out.len() == expected).then_some(out)
}

/// Puts a look together from its parts as they arrive.
#[derive(Debug, Default)]
pub struct Gathering {
    current: Option<(u64, u16, u16)>,
    bytes: Vec<u8>,
}

impl Gathering {
    /// Takes in a part: the look and what tells it, with the last.
    pub fn take(
        &mut self,
        look: u64,
        (width, height): (u16, u16),
        hotspot: (u16, u16),
        last: bool,
        bytes: &[u8],
    ) -> Option<(u64, Look)> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            self.bytes.clear();
            self.current = None;
            return None;
        }
        let key = (look, width, height);
        if self.current != Some(key) {
            self.bytes.clear();
            self.current = Some(key);
        }
        let expected = usize::from(width) * usize::from(height) * PIXEL;
        // Packed, a picture comes to at most a run for each of its pixels.
        if self.bytes.len() + bytes.len() > expected / PIXEL * (2 + PIXEL) {
            self.bytes.clear();
            self.current = None;
            return None;
        }
        self.bytes.extend_from_slice(bytes);
        if !last {
            return None;
        }
        self.current = None;
        let packed = std::mem::take(&mut self.bytes);
        let pixels = unpack(&packed, expected)?;
        Some((
            look,
            Look {
                width,
                height,
                hotspot,
                pixels,
            },
        ))
    }
}

#[cfg(test)]
mod tests;
