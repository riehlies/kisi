//! Threads within one solution. The work is cut into blocks that do not depend on the number of threads, and
//! sums are taken in the order of the blocks: every number of threads gives the same bits.

use std::any::Any;
use std::cell::Cell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// Threads by default (fewer on machines with fewer CPUs), as in `kisi_core::par`.
const DEFAULT: usize = 4;
/// Whether this build has threads: native, and WebAssembly with a shared memory (kisi.mjs).
const THREADS: bool = cfg!(any(not(target_arch = "wasm32"), target_os = "wasi"));
/// What a host sets that a WebAssembly module cannot find out: threads to use, CPUs (0: not set).
static HOST: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

thread_local! {
    /// inside a block: work within it stays on its thread
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// Called by the host of a WebAssembly module with threads.
pub fn set_host(threads: usize, cpus: usize) {
    HOST[0].store(threads, Ordering::Relaxed);
    HOST[1].store(cpus, Ordering::Relaxed);
}

fn cpus() -> usize {
    match HOST[1].load(Ordering::Relaxed) {
        0 => std::thread::available_parallelism().map_or(1, usize::from),
        n => n,
    }
}

/// The threads of `map`: `KISI_THREADS`, else the CPUs, at most `DEFAULT`.
fn threads() -> usize {
    match HOST[0].load(Ordering::Relaxed) {
        0 => {
            let set = std::env::var("KISI_THREADS").ok().and_then(|v| v.trim().parse().ok());
            set.filter(|&n: &usize| n >= 1).unwrap_or_else(|| cpus().min(DEFAULT))
        }
        n => n,
    }
}

/// `f` on every item, on as many threads as there are; the results in the order of the items.
pub(crate) fn map<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    map_on(threads(), items, f)
}

/// `map` on up to `n` threads, at most the CPUs.
pub(crate) fn map_capped<T: Send, R: Send>(n: usize, items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    map_on(n.min(cpus()), items, f)
}

fn map_on<T: Send, R: Send>(n: usize, items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let n = n.min(items.len());
    if n <= 1 || !THREADS || INSIDE.get() {
        return items.into_iter().map(f).collect();
    }
    let mut out: Vec<Option<R>> = items.iter().map(|_| None).collect();
    let work = Mutex::new(items.into_iter().zip(out.iter_mut()));
    POOL.run(n - 1, &|| loop {
        let next = lock(&work).next();
        let Some((item, slot)) = next else { break };
        *slot = Some(f(item));
    });
    drop(work);
    out.into_iter().map(Option::unwrap).collect()
}

/// Threads that wait for work between the calls: an iterative solution applies its operator hundreds of times,
/// and a thread of kisi.mjs is a Node worker, which takes tens of milliseconds to start.
struct Pool {
    state: Mutex<State>,
    wake: Condvar,
    done: Condvar,
}

struct State {
    job: Option<&'static (dyn Fn() + Sync)>,
    /// pool threads the job may still get
    open: usize,
    /// pool threads working on the job
    active: usize,
    started: usize,
    panic: Option<Box<dyn Any + Send>>,
}

static POOL: Pool = Pool {
    state: Mutex::new(State { job: None, open: 0, active: 0, started: 0, panic: None }),
    wake: Condvar::new(),
    done: Condvar::new(),
};

/// (a panic is passed on by `Pool::run`, it does not spoil the data behind the lock)
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn inside(f: &(dyn Fn() + Sync)) -> std::thread::Result<()> {
    let outer = INSIDE.replace(true);
    let r = catch_unwind(AssertUnwindSafe(f));
    INSIDE.set(outer);
    r
}

impl Pool {
    /// `f` on this thread and on up to `extra` others, until all of them have returned. `f` hands out its own work,
    /// so a thread that comes late finds none; a second caller at the same time works alone.
    fn run(&'static self, extra: usize, f: &(dyn Fn() + Sync)) {
        let mut s = lock(&self.state);
        if s.job.is_some() {
            drop(s);
            return inside(f).unwrap_or_else(|e| resume_unwind(e));
        }
        while s.started < extra {
            if std::thread::Builder::new().name("kisi".into()).spawn(|| self.work()).is_err() {
                break;
            }
            s.started += 1;
        }
        // SAFETY: only the lifetime changes. The reference is given to pool threads through `job` alone, each
        // counted in `active` under the lock while it uses it; this function clears `job` and waits until
        // `active` is 0 before it returns, also when `f` panics (`inside` catches it).
        s.job = Some(unsafe { std::mem::transmute::<&(dyn Fn() + Sync), &'static (dyn Fn() + Sync)>(f) });
        s.open = extra;
        drop(s);
        self.wake.notify_all();
        let mine = inside(f);
        let mut s = lock(&self.state);
        s.open = 0;
        while s.active > 0 {
            s = self.done.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        s.job = None;
        let theirs = s.panic.take();
        drop(s);
        if let Some(e) = mine.err().or(theirs) {
            resume_unwind(e);
        }
    }

    fn work(&self) {
        let mut s = lock(&self.state);
        loop {
            let Some(f) = s.job.filter(|_| s.open > 0) else {
                s = self.wake.wait(s).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            s.open -= 1;
            s.active += 1;
            drop(s);
            let r = inside(f);
            s = lock(&self.state);
            s.active -= 1;
            if let Err(e) = r {
                s.panic = Some(e);
            }
            if s.active == 0 {
                self.done.notify_all();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_order_and_stays_on_its_thread_inside() {
        for n in [1, 2, 7] {
            let r = map_on(n, (0..100).collect(), |i: usize| {
                let id = std::thread::current().id();
                let inner = map_on(4, vec![i, i + 1], |k| (k * k, std::thread::current().id() == id));
                (inner.iter().map(|x| x.0).collect::<Vec<_>>(), inner.iter().all(|x| x.1))
            });
            for (i, (squares, own_thread)) in r.into_iter().enumerate() {
                assert_eq!(squares, [i * i, (i + 1) * (i + 1)]);
                // (with one thread outside, the work inside may have the others)
                assert!(own_thread || n == 1);
            }
        }
    }

    #[test]
    fn callers_at_the_same_time_and_a_panic() {
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..200 {
                        assert_eq!(map_on(3, (0..50).collect(), |i: u64| i * 2).iter().sum::<u64>(), 2450);
                    }
                });
            }
        });
        let r = catch_unwind(|| map_on(3, (0..50).collect(), |i: u64| if i == 30 { panic!("thirty") } else { i }));
        assert_eq!(r.unwrap_err().downcast_ref::<&str>(), Some(&"thirty"));
        // and the pool still works
        assert_eq!(map_on(3, vec![1, 2, 3], |i| i + 1), [2, 3, 4]);
    }
}
