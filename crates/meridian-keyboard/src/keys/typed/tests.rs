use super::*;

#[test]
fn the_word_before_the_cursor_is_its_letters_and_apostrophes() {
    assert_eq!(word_before("say hel"), "hel");
    assert_eq!(word_before("it's don't"), "don't");
    assert_eq!(word_before("'quoted"), "quoted");
    assert_eq!(word_before("end. "), "");
    assert_eq!(word_before("слово"), "слово");
    assert_eq!(word_before(""), "");
}

#[test]
fn offer_queue_coalesces_overlapping_requests_and_discards_stale_results() {
    let mut queue = OfferQueue::default();
    let first = queue.request().expect("first request dispatches");
    // Rapid burst while first job is in flight coalesces instead of spawning overlapping jobs.
    assert_eq!(queue.request(), None);
    assert_eq!(queue.request(), None);

    // Completing the first job marks it stale and requests one redispatch for the latest word.
    assert_eq!(queue.finish(first), (false, true));
    let second = queue.request().expect("redispatch launches latest word");
    assert_eq!(queue.finish(second), (true, false));

    // Clearing while in flight discards both the stale result and any queued redispatch.
    let third = queue.request().expect("third request dispatches");
    assert_eq!(queue.request(), None);
    queue.clear();
    assert_eq!(queue.finish(third), (false, false));
}
