//! The command token pool: size, priority order, FIFO ties, stopping.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vitrify_cli::engine::pool::CommandPool;

fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_size_of_zero_means_one_token_per_core_and_a_pool_is_never_empty() {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    assert_eq!(CommandPool::<u8>::from_jobs(0).size(), cores);
    assert_eq!(CommandPool::<u8>::from_jobs(3).size(), 3);
    assert_eq!(CommandPool::<u8>::new(0).size(), 1);
}

#[test]
fn never_more_than_its_size_at_once() {
    let pool = CommandPool::new(3);
    let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for t in 0..8u32 {
            let (pool, now, most) = (pool.clone(), &now, &most);
            s.spawn(move || {
                for _ in 0..40 {
                    let _token = pool.acquire(t % 3);
                    let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_micros(200));
                    now.fetch_sub(1, Ordering::SeqCst);
                }
            });
        }
    });
    assert_eq!(most.load(Ordering::SeqCst), 3);
    assert_eq!(pool.held(), 0);
    assert_eq!(pool.waiting(), 0);
}

#[test]
fn served_by_priority_then_arrival() {
    let pool = CommandPool::new(1);
    let order = Arc::new(Mutex::new(Vec::new()));
    let first = pool.acquire((0, 0));
    let mut threads = Vec::new();
    // arrivals in this order: who, priority key (greatest first)
    let arrivals = [("a", 0), ("b", 5), ("c", 0), ("d", 5), ("e", -1)];
    for (n, (who, key)) in arrivals.into_iter().enumerate() {
        let (queue, order) = (pool.clone(), Arc::clone(&order));
        threads.push(std::thread::spawn(move || {
            let _token = queue.acquire((key, 0));
            order.lock().unwrap().push(who);
        }));
        // the next arrives only once this one is queued
        wait_until("a waiter to queue", || pool.waiting() == n + 1);
    }
    drop(first);
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["b", "d", "a", "c", "e"]);
}

#[test]
fn a_composite_key_orders_by_its_parts() {
    // the key is any ordered type: here longest test time, then slug reversed
    let pool = CommandPool::new(1);
    let order = Arc::new(Mutex::new(Vec::new()));
    let first = pool.acquire((0u64, std::cmp::Reverse("")));
    let mut threads = Vec::new();
    let arrivals = [("api", 30u64), ("calc", 90), ("web", 90)];
    for (n, (slug, seconds)) in arrivals.into_iter().enumerate() {
        let (queue, order) = (pool.clone(), Arc::clone(&order));
        threads.push(std::thread::spawn(move || {
            let _token = queue.acquire((seconds, std::cmp::Reverse(slug)));
            order.lock().unwrap().push(slug);
        }));
        wait_until("a waiter to queue", || pool.waiting() == n + 1);
    }
    drop(first);
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["calc", "web", "api"]);
}

#[test]
fn a_token_goes_back_when_its_holder_panics() {
    let pool = CommandPool::new(1);
    let p = pool.clone();
    let died = std::thread::spawn(move || {
        let _token = p.acquire(0);
        panic!("a command runner fell over");
    })
    .join();
    assert!(died.is_err());
    assert_eq!(pool.held(), 0);
    let _again = pool.acquire(0);
    assert_eq!(pool.held(), 1);
}

#[test]
fn a_waiter_told_to_stop_leaves_the_queue_and_leaks_nothing() {
    let pool = CommandPool::new(1);
    let held = pool.acquire(0);
    assert!(pool.acquire_unless(0, &|| true).is_none());
    assert_eq!(pool.waiting(), 0);

    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let waiter = s.spawn(|| {
            pool.acquire_unless(9, &|| stop.load(Ordering::SeqCst))
                .is_none()
        });
        wait_until("the waiter to queue", || pool.waiting() == 1);
        stop.store(true, Ordering::SeqCst);
        assert!(waiter.join().unwrap());
    });
    drop(held);
    assert!(
        pool.acquire_unless(0, &|| true).is_some(),
        "a free token is taken at once"
    );
    assert_eq!(pool.held(), 0);
    assert_eq!(pool.waiting(), 0);
}
