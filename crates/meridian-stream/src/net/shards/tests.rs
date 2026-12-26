use super::*;
use crate::net::MIN_DATAGRAM;

const OVERHEAD_SOME: Recovery = kept(0.12);

const fn kept(share: f32) -> Recovery {
    Recovery { share, least: 2 }
}

fn picture(length: usize) -> Vec<u8> {
    (0..length).map(|at| (at * 31 % 251) as u8).collect()
}

fn deliver(
    assembler: &mut Assembler,
    number: u32,
    length: usize,
    overhead: Recovery,
    lost: impl Fn(usize) -> bool,
) -> Option<Whole> {
    let content = picture(length);
    let shards = cut(&content, overhead, SHARD_BYTES).unwrap();
    let counted = counts(length, overhead, SHARD_BYTES);
    let now = Instant::now();
    let mut whole = None;
    for (at, (header, shard)) in headers(number, None, false, length, 0, 0, counted)
        .zip(&shards)
        .enumerate()
    {
        if !lost(at)
            && let Some(done) = assembler.take(&header, shard, now).unwrap()
        {
            whole = Some(done);
        }
    }
    whole
}

#[test]
fn a_picture_with_nothing_lost_comes_out_whole() {
    let mut assembler = Assembler::default();
    let whole = deliver(&mut assembler, 0, 70_000, kept(0.2), |_| false).unwrap();
    assert_eq!(whole.bytes, picture(70_000));
}

#[test]
fn a_picture_comes_back_from_recovery_shards() {
    let mut assembler = Assembler::default();
    // Every tenth shard, and a run of four in a row.
    let whole = deliver(&mut assembler, 0, 70_000, kept(0.25), |at| {
        at % 10 == 0 || (20..24).contains(&at)
    })
    .unwrap();
    assert_eq!(whole.bytes, picture(70_000));
}

#[test]
fn too_many_lost_leaves_it_coming() {
    let mut assembler = Assembler::default();
    assert!(deliver(&mut assembler, 3, 70_000, kept(0.1), |at| at % 2 == 0).is_none());
    assert!(assembler.coming.contains_key(&3));
    assembler.give_up_before(4);
    assert!(!assembler.coming.contains_key(&3));
    assert!(assembler.given_up > 0);
}

#[test]
fn a_small_picture_still_has_shards_to_lose() {
    let mut assembler = Assembler::default();
    let whole = deliver(&mut assembler, 0, 10, kept(0.1), |at| at == 0).unwrap();
    assert_eq!(whole.bytes, picture(10));
}

#[test]
fn only_so_many_pictures_are_kept_coming() {
    let mut assembler = Assembler::default();
    let shard = vec![0; SHARD_BYTES];
    let now = Instant::now();
    for number in 0..MAX_COMING as u32 * 2 {
        let header = headers(number, None, false, SHARD_BYTES * 2, 0, 0, (2, 2))
            .next()
            .unwrap();
        assert!(assembler.take(&header, &shard, now).unwrap().is_none());
    }
    assert_eq!(assembler.coming.len(), MAX_COMING);
    assert!(!assembler.coming.contains_key(&0));
    assert!(assembler.coming.contains_key(&(MAX_COMING as u32 * 2 - 1)));
}

#[test]
fn a_picture_whole_before_the_one_ahead_counts_none_of_its_own_as_given_up() {
    let mut assembler = Assembler::default();
    assert!(deliver(&mut assembler, 0, 70_000, kept(0.1), |at| at % 2 == 0).is_none());
    let short = assembler.coming[&0].originals - assembler.coming[&0].shards.len();
    // Picture 1 is whole from its own shards; its recovery shards follow.
    assert!(deliver(&mut assembler, 1, 70_000, kept(0.1), |_| false).is_some());
    assembler.done_with(1);
    assert_eq!(assembler.given_up, short as u64);
}

#[test]
fn shards_lost_on_the_way_are_counted_apart_from_those_given_up() {
    let mut assembler = Assembler::default();
    let (originals, recovery) = counts(70_000, kept(0.25), SHARD_BYTES);
    // Two of its own lost and made up for, and one recovery shard.
    let lost = |at: usize| at == 3 || at == 7 || at == originals + 1;
    assert!(deliver(&mut assembler, 0, 70_000, kept(0.25), lost).is_some());
    assembler.done_with(0);
    // Known once the next picture has started coming, as the last of a
    // picture's shards may be lost too.
    deliver(&mut assembler, 2, 100, kept(0.1), |_| false);
    assert_eq!(assembler.repaired, 2);
    assert_eq!(assembler.given_up, 0);
    assert_eq!(assembler.lost, 3);
    assert_eq!(
        assembler.got,
        (originals + recovery - 3
            + counts(100, kept(0.1), SHARD_BYTES).0
            + counts(100, kept(0.1), SHARD_BYTES).1) as u64
    );
}

#[test]
fn a_picture_cut_for_the_least_datagram_comes_back_whole() {
    let shard = shard_bytes(MIN_DATAGRAM);
    let content = picture(30_000);
    let counted = counts(content.len(), kept(0.2), shard);
    let shards = cut(&content, kept(0.2), shard).unwrap();
    let mut assembler = Assembler::default();
    let now = Instant::now();
    let whole = headers(0, None, false, content.len(), 0, 0, counted)
        .zip(&shards)
        .enumerate()
        .filter(|(at, _)| at % 7 != 3)
        .find_map(|(_, (header, shard))| assembler.take(&header, shard, now).unwrap());
    assert_eq!(whole.map(|whole| whole.bytes), Some(content));
}

#[test]
fn what_fits_a_budget_goes_in_it_and_nothing_much_larger_would() {
    for bytes in [0, 1, 300, 1399, 1400, 1401, 2800, 30_000, 250_000] {
        for overhead in [OVERHEAD_SOME, kept(0.3)] {
            let sent = sent_bytes(bytes, overhead, SHARD_BYTES);
            let fits = fitting(sent, overhead, SHARD_BYTES);
            assert!(fits >= bytes, "{bytes}: {fits} in {sent}");
            assert!(sent_bytes(fits, overhead, SHARD_BYTES) <= sent, "{bytes}");
        }
    }
    // A small picture's two recovery shards make it cost three times its
    // size, a large one's barely more than its share.
    assert_eq!(
        sent_bytes(300, kept(0.1), SHARD_BYTES),
        3 * (300 + SEALING + ShardHeader::SIZE)
    );
    assert!(sent_bytes(100_000, kept(0.1), SHARD_BYTES) < 100_000 * 6 / 5);
}

#[test]
fn a_picture_left_short_tells_how_many_of_its_shards_came() {
    let mut assembler = Assembler::default();
    let (originals, _) = counts(30_000, kept(0.1), SHARD_BYTES);
    assert!(deliver(&mut assembler, 0, 30_000, kept(0.1), |at| at >= 5).is_none());
    let came = assembler.came(0).unwrap();
    assert_eq!((came.bytes, came.shards), (30_000, 5));
    assert!(usize::from(came.shards) < originals);
    assert_eq!(assembler.came(1), None);
}

#[test]
fn a_small_picture_goes_in_shards_its_own_size() {
    let content = picture(300);
    let shards = cut(&content, kept(0.1), SHARD_BYTES).unwrap();
    assert!(shards.iter().all(|shard| shard.len() == 300), "{shards:?}");
    let evenly = cut(&picture(SHARD_BYTES + 1), kept(0.1), SHARD_BYTES).unwrap();
    // Two shards of half as much each, not one whole and one of a byte.
    assert!(
        evenly
            .iter()
            .all(|shard| shard.len() <= SHARD_BYTES / 2 + 2)
    );
    let mut assembler = Assembler::default();
    let counted = counts(content.len(), kept(0.1), SHARD_BYTES);
    let now = Instant::now();
    let whole = headers(0, None, false, content.len(), 0, 0, counted)
        .zip(&shards)
        .skip(1)
        .find_map(|(header, shard)| assembler.take(&header, shard, now).unwrap());
    assert_eq!(whole.map(|whole| whole.bytes), Some(content));
}

#[test]
fn a_shard_of_another_size_than_its_picture_s_is_not_taken() {
    let mut assembler = Assembler::default();
    let now = Instant::now();
    let mut headers = headers(0, None, false, 2000, 0, 0, (2, 2));
    let first = headers.next().unwrap();
    assert!(
        assembler
            .take(&first, &vec![1; SHARD_BYTES], now)
            .unwrap()
            .is_none()
    );
    let small = vec![1; shard_bytes(MIN_DATAGRAM)];
    assert!(
        assembler
            .take(&headers.next().unwrap(), &small, now)
            .unwrap()
            .is_none()
    );
    assert_eq!(assembler.coming[&0].shards.len(), 1);
}

#[test]
fn a_picture_short_of_shards_asks_for_as_many_as_it_lacks() {
    let mut assembler = Assembler::default();
    let (originals, recovery) = counts(70_000, kept(0.1), SHARD_BYTES);
    // Its last originals and all recovery shards lost but one.
    let lost = |at: usize| (originals - 4..originals + recovery - 1).contains(&at);
    assert!(deliver(&mut assembler, 0, 70_000, kept(0.1), lost).is_none());
    let missing = assembler.missing(0).unwrap();
    assert_eq!(
        missing,
        (originals as u16 - 4..originals as u16 - 1).collect::<Vec<_>>()
    );
    assert_eq!(assembler.missing(1), None);
}

#[test]
fn shards_sent_again_make_a_picture_whole_and_hide_nothing_lost() {
    let mut assembler = Assembler::default();
    let content = picture(30_000);
    let counted = counts(content.len(), kept(0.1), SHARD_BYTES);
    let shards = cut(&content, kept(0.1), SHARD_BYTES).unwrap();
    let headers: Vec<_> = headers(0, None, false, content.len(), 0, 0, counted).collect();
    let start = Instant::now();
    let (originals, recovery) = counted;
    for at in 0..originals - 2 {
        assert!(
            assembler
                .take(&headers[at], &shards[at], start)
                .unwrap()
                .is_none()
        );
    }
    let late = start + std::time::Duration::from_millis(5);
    let mut whole = None;
    for index in assembler.missing(0).unwrap() {
        let header = ShardHeader {
            again: true,
            ..headers[usize::from(index)]
        };
        whole = assembler
            .take(&header, &shards[usize::from(index)], late)
            .unwrap()
            .or(whole);
    }
    let whole = whole.unwrap();
    assert_eq!(whole.bytes, content);
    assert_eq!(whole.last, start, "the time it took the first sending");
    assert_eq!(assembler.came_again, 2);
    assembler.done_with(0);
    deliver(&mut assembler, 2, 100, kept(0.1), |_| false);
    assert_eq!(assembler.lost, (2 + recovery) as u64);
}

#[test]
fn a_picture_given_up_on_is_not_taken_again() {
    let mut assembler = Assembler::default();
    assembler.done_with(5);
    assert!(deliver(&mut assembler, 5, 100, kept(0.1), |_| false).is_none());
}

#[test]
fn shard_with_mismatched_counts_or_bytes_is_rejected_without_poisoning() {
    let mut assembler = Assembler::default();
    let now = Instant::now();
    let content = b"abcdefgh";
    let shards = cut(
        content,
        Recovery {
            share: 0.5,
            least: 1,
        },
        4,
    )
    .expect("cut");
    assert_eq!(shards.len(), 3);
    let hdrs: Vec<_> = headers(0, None, false, content.len(), 0, 0, (2, 1)).collect();

    assert!(
        assembler
            .take(&hdrs[0], &shards[0], now)
            .expect("first shard")
            .is_none()
    );

    let mismatched = ShardHeader {
        index: 3,
        originals: 3,
        recovery: 1,
        bytes: 12,
        ..hdrs[0]
    };
    let rejected = assembler
        .take(&mismatched, &shards[0], now)
        .expect("mismatched shard must not poison ReedSolomon decoding");
    assert!(rejected.is_none());
    assert_eq!(assembler.coming[&0].shards.len(), 1);

    let whole = assembler
        .take(&hdrs[1], &shards[1], now)
        .expect("second valid shard")
        .expect("picture completes");
    assert_eq!(whole.bytes, content);
}

#[test]
fn fitting_bounds_huge_budget_without_overflow_or_long_loop() {
    let started = Instant::now();
    let fit = fitting(usize::MAX, OVERHEAD_SOME, SHARD_BYTES);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "fitting took {:?}",
        started.elapsed()
    );
    assert!(fit <= MAX_SHARDS * SHARD_BYTES);
    assert_eq!(fitting(10_000, OVERHEAD_SOME, 0), 0);
}

#[test]
fn assembler_bounds_aggregate_incomplete_bytes() {
    let mut assembler = Assembler::default();
    let now = Instant::now();
    let shard = vec![0xAB_u8; SHARD_BYTES];
    let originals = 30_000_u16;
    let total_bytes = u32::from(originals) * SHARD_BYTES as u32;
    // Feed 3 large incomplete pictures (each ~40 MiB); aggregate held bytes
    // must remain capped at 64 MiB.
    for number in 0..3_u32 {
        for index in 0..29_000_u16 {
            let header = ShardHeader {
                number,
                refers_to: None,
                refines: false,
                again: false,
                bytes: total_bytes,
                index,
                originals,
                recovery: 0,
                told_us: 0,
                sent_us: 0,
                after_input: 0,
            };
            assert!(assembler.take(&header, &shard, now).unwrap().is_none());
        }
    }
    let held: usize = assembler
        .coming
        .values()
        .map(|coming| coming.shards.len() * coming.shard)
        .sum();
    assert!(
        held <= 64 * 1024 * 1024,
        "assembler held {held} bytes (> 64 MiB)"
    );
}
