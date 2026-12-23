use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Barrier,
        atomic::{AtomicU8, Ordering},
    },
};

use super::*;

#[test]
fn one_value_of_each_type_is_kept() {
    let map = UserDataMap::new();
    assert!(map.insert_if_missing(|| 1_u32));
    assert!(!map.insert_if_missing(|| 2_u32));
    assert_eq!(*map.get_or_insert(|| "first"), "first");
    assert_eq!(*map.get_or_insert(|| "second"), "first");
    assert_eq!(map.get::<u32>(), Some(&1));
    assert_eq!(map.get::<u64>(), None);
}

#[test]
fn values_lent_out_stay_put_as_more_are_added() {
    let map = UserDataMap::new();
    let first = map.get_or_insert(|| AtomicU8::new(1));
    for value in 0..100_u16 {
        map.insert_if_missing(|| [value; 1]);
    }
    first.store(2, Ordering::Relaxed);
    assert_eq!(
        map.get::<AtomicU8>()
            .map(|value| value.load(Ordering::Relaxed)),
        Some(2)
    );
}

#[test]
fn a_value_inserted_while_one_is_made_wins() {
    let map = UserDataMap::new();
    let inserted = map.insert_if_missing(|| {
        map.insert_if_missing(|| 1_u16);
        map.insert_if_missing(|| 1_u8);
        2_u8
    });
    assert_eq!(
        (inserted, map.get::<u8>(), map.get::<u16>()),
        (false, Some(&1), Some(&1))
    );
}

#[test]
fn of_inserts_racing_one_wins() {
    let map = UserDataMap::new();
    let barrier = Barrier::new(8);
    let won = thread::scope(|scope| {
        let racers: Vec<_> = (0..8_u8)
            .map(|racer| {
                let (map, barrier) = (&map, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    map.insert_if_missing(|| racer)
                })
            })
            .collect();
        racers
            .into_iter()
            .map(|racer| racer.join().expect("a racer"))
            .filter(|&won| won)
            .count()
    });
    assert_eq!(won, 1);
}

#[test]
fn values_are_dropped_with_the_map() {
    let held = Arc::new(());
    let map = UserDataMap::new();
    map.insert_if_missing(|| Arc::clone(&held));
    drop(map);
    assert_eq!(Arc::strong_count(&held), 1);
}

#[test]
fn a_value_bound_to_its_thread_is_used_there_only() {
    let bound = ThreadBound::new(Cell::new(1));
    bound.set(2);
    let elsewhere = thread::scope(|scope| scope.spawn(|| bound.get()).join());
    assert!(elsewhere.is_err());
    assert_eq!(bound.get(), 2);
}

#[test]
fn a_value_bound_to_its_thread_is_dropped_there_only() {
    let held = Rc::new(());
    drop(ThreadBound::new(Rc::clone(&held)));
    assert_eq!(Rc::strong_count(&held), 1);
    let bound = ThreadBound::new(Rc::clone(&held));
    thread::spawn(move || drop(bound))
        .join()
        .expect("the dropping thread");
    assert_eq!(Rc::strong_count(&held), 2);
}
