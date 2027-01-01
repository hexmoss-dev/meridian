//! Shard stream assembly: Reed-Solomon decoding, wrap-around sequence math,
//! and bounded in-flight buffer eviction.

#![no_main]

use std::time::Instant;

use libfuzzer_sys::fuzz_target;
use meridian_stream::net::{shards::Assembler, wire::ShardHeader};

const MAX_CHUNKS: usize = 64;

fuzz_target!(|data: &[u8]| {
    let now = Instant::now();
    let mut assembler = Assembler::default();

    if let Some((header, body)) = ShardHeader::read(data) {
        let _ = assembler.take(&header, body, now);
    }

    let mut rest = data;
    for _ in 0..MAX_CHUNKS {
        let Some((len_bytes, tail)) = rest.split_at_checked(2) else {
            break;
        };
        let len = usize::from(u16::from_le_bytes([len_bytes[0], len_bytes[1]]));
        let Some((chunk, next)) = tail.split_at_checked(len) else {
            break;
        };
        rest = next;
        if let Some((header, body)) = ShardHeader::read(chunk) {
            let _ = assembler.take(&header, body, now);
        }
    }
});
