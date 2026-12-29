//! Calls the app on a thread of its own, so that a slow app cannot hold up the network, and
//! an app that calls back cannot lock itself out.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use crate::{Listener, News, Photo, Taken, Wake};

/// A listener and whether somebody still wants to hear from it.
pub struct Ear {
    listener: Listener,
    open: AtomicBool,
}

impl Ear {
    pub fn new(listener: Listener) -> Arc<Ear> {
        Arc::new(Ear {
            listener,
            open: AtomicBool::new(true),
        })
    }

    pub fn close(&self) {
        self.open.store(false, Ordering::Relaxed);
    }
}

/// A `Taken` that is called exactly once, whatever happens to it.
pub struct Promise(Option<Taken>);

pub const STOPPED: &str = "The connection to the phone was closed. Take the picture again.";

impl Promise {
    pub fn new(taken: Taken) -> Promise {
        Promise(Some(taken))
    }

    fn keep(mut self, result: Result<Photo, String>) {
        if let Some(taken) = self.0.take() {
            guarded(|| taken(result));
        }
    }
}

impl Drop for Promise {
    /// Only when everything is being stopped.
    fn drop(&mut self) {
        let Some(taken) = self.0.take() else { return };
        // Not on this thread: it may be the caller's, who may hold a lock.
        let call = move || guarded(|| taken(Err(STOPPED.into())));
        let _ = std::thread::Builder::new()
            .name("phone news".into())
            .spawn(call);
    }
}

fn guarded(call: impl FnOnce()) {
    // The other listeners and the stills still to come are more important than this panic, which
    // has been printed.
    let _ = catch_unwind(AssertUnwindSafe(call));
}

enum Job {
    Tell(Arc<Ear>, News),
    Keep(Promise, Result<Photo, String>),
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    wake: bool,
    done: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    more: Condvar,
}

/// Dropping it ends the thread after everything was said.
pub struct Messenger(Arc<Shared>);

impl Messenger {
    pub fn start(wake: Wake) -> std::io::Result<Messenger> {
        let shared = Arc::new(Shared::default());
        let its = shared.clone();
        std::thread::Builder::new()
            .name("phone news".into())
            .spawn(move || run(&its, &wake))?;
        Ok(Messenger(shared))
    }

    pub fn tell(&self, ear: &Arc<Ear>, news: News) {
        let mut queue = self.queue();
        if matches!(news, News::Picture(_)) {
            // Only the newest picture is of interest.
            queue.jobs.retain(
                |job| !matches!(job, Job::Tell(other, News::Picture(_)) if Arc::ptr_eq(other, ear)),
            );
        }
        queue.jobs.push_back(Job::Tell(ear.clone(), news));
        self.0.more.notify_one();
    }

    pub fn keep(&self, promise: Promise, result: Result<Photo, String>) {
        self.queue().jobs.push_back(Job::Keep(promise, result));
        self.0.more.notify_one();
    }

    pub fn wake(&self) {
        self.queue().wake = true;
        self.0.more.notify_one();
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.0.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Messenger {
    fn drop(&mut self) {
        self.queue().done = true;
        self.0.more.notify_one();
    }
}

fn run(shared: &Shared, wake: &Wake) {
    loop {
        let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        while queue.jobs.is_empty() && !queue.wake && !queue.done {
            queue = shared.more.wait(queue).unwrap_or_else(|e| e.into_inner());
        }
        let woken = std::mem::take(&mut queue.wake);
        let job = queue.jobs.pop_front();
        let done = queue.done;
        drop(queue);
        if woken {
            guarded(|| wake());
        }
        match job {
            Some(Job::Tell(ear, news)) if ear.open.load(Ordering::Relaxed) => {
                guarded(|| (ear.listener)(news));
            }
            Some(Job::Tell(..)) => {}
            Some(Job::Keep(promise, result)) => promise.keep(result),
            None if done => return,
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "news_tests.rs"]
mod tests;
