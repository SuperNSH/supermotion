use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

pub(crate) fn map<T: Send>(count: usize, threads: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    map_with(count, threads, || (), |(), index| work(index))
}

pub(crate) fn map_with<S, T: Send>(
    count: usize,
    threads: usize,
    scratch: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) -> T + Sync,
) -> Vec<T> {
    let workers = threads.clamp(1, count.max(1));
    if workers == 1 {
        let mut state = scratch();
        return (0..count).map(|index| work(&mut state, index)).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<T>> = (0..count).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut state = scratch();
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            return done;
                        }
                        done.push((index, work(&mut state, index)));
                    }
                })
            })
            .collect();
        for handle in handles {
            for (index, value) in handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)) {
                results[index] = Some(value);
            }
        }
    });
    results.into_iter().flatten().collect()
}

pub(crate) fn for_each<T: Send>(items: Vec<T>, threads: usize, work: impl Fn(T) + Sync) {
    let slots: Vec<Mutex<Option<T>>> = items.into_iter().map(|item| Mutex::new(Some(item))).collect();
    map(slots.len(), threads, |index| {
        if let Some(item) = slots[index].lock().unwrap_or_else(PoisonError::into_inner).take() {
            work(item);
        }
    });
}
