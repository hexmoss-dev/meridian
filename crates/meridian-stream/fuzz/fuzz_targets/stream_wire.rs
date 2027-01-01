//! Stream wire decoders: shard headers, repairs, reports, control messages,
//! rumble, steering, input batches, and pairing datagrams.

#![no_main]

use libfuzzer_sys::fuzz_target;
use meridian_stream::net::{
    input::{Receiving, read_heard},
    pair,
    steer::Steer,
    wire::{Message, Repair, Report, Rumble, ShardHeader},
};

fuzz_target!(|data: &[u8]| {
    let _ = ShardHeader::read(data);
    let _ = Repair::read(data);
    let _ = Report::read(data);
    let _ = Message::read(data);
    let _ = Rumble::read(data);
    let _ = Steer::read(data);
    let _ = read_heard(data);
    let _ = pair::read(data);

    let mut receiving = Receiving::default();
    let _ = receiving.take(data);
    if let Some((&split, rest)) = data.split_first() {
        let cut = usize::from(split).min(rest.len());
        let (first, second) = rest.split_at(cut);
        let _ = receiving.take(first);
        let _ = receiving.take(second);
    }
});
