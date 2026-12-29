//! Between the user of a camera, the thread that calls back, and the thread that talks to the
//! camera.
//!
//! There are two threads for each camera because a call into libgphoto2 cannot be interrupted. If
//! one hangs, the other thread can still tell the user, and answer photos that will never come.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{Listener, News, Photo, Taken, words};

#[derive(Default)]
pub struct Line {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// The user has dropped the camera.
    closed: bool,
    /// Photos that were asked for and not begun.
    wanted: VecDeque<Taken>,
    /// The photo that is being taken.
    current: Option<Taken>,
    /// What the user is still to be told, in this order.
    answers: VecDeque<Answer>,
    /// Until when the call to the camera that is going on should have returned.
    due: Option<Instant>,
    /// Why the camera cannot be used any more.
    failed: Option<String>,
    /// The thread that talks to the camera has ended.
    ended: bool,
}

enum Answer {
    Picture(Vec<u8>),
    Photo(Taken, Result<Photo, String>),
    Failed(String),
}

/// What the camera should do next.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Photo,
    Close,
    /// Nothing for now.
    Nothing,
}

impl State {
    /// The camera is done for: everything that was asked for is answered, then the user is told.
    fn fail(&mut self, why: String) {
        if self.failed.is_some() {
            return;
        }
        for taken in self.current.take().into_iter().chain(self.wanted.drain(..)) {
            self.answers
                .push_back(Answer::Photo(taken, Err(why.clone())));
        }
        self.answers.push_back(Answer::Failed(why.clone()));
        self.failed = Some(why);
    }
}

/// For the user of the camera. Never waits.
impl Line {
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    pub fn want(&self, taken: Taken) {
        self.lock().wanted.push_back(taken);
        self.changed.notify_all();
    }
}

/// For the thread that talks to the camera.
impl Line {
    /// Waits this long at most for something to do.
    pub fn next(&self, wait: Duration) -> Next {
        let mut state = self.lock();
        let until = Instant::now() + wait;
        loop {
            if state.closed || state.failed.is_some() {
                return Next::Close;
            }
            if state.current.is_none() {
                state.current = state.wanted.pop_front();
            }
            if state.current.is_some() {
                return Next::Photo;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Next::Nothing;
            }
            state = self.wait(state, left);
        }
    }

    /// Waits this long. False if the camera is to be closed, at once in that case.
    pub fn pause(&self, wait: Duration) -> bool {
        let mut state = self.lock();
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let open = !state.closed && state.failed.is_none();
            if !open || left.is_zero() {
                return open;
            }
            state = self.wait(state, left);
        }
    }

    /// Runs a call to the camera that should not take longer than this.
    pub fn limited<T>(&self, limit: Duration, call: impl FnOnce() -> T) -> T {
        self.lock().due = Some(Instant::now() + limit);
        self.changed.notify_all();
        let result = call();
        self.lock().due = None;
        result
    }

    /// Replaces an earlier picture that the user has not got yet, so that a slow one is never
    /// behind.
    pub fn picture(&self, jpeg: Vec<u8>) {
        let mut state = self.lock();
        if state.closed || state.failed.is_some() {
            return;
        }
        if matches!(state.answers.back(), Some(Answer::Picture(_))) {
            state.answers.pop_back();
        }
        state.answers.push_back(Answer::Picture(jpeg));
        self.changed.notify_all();
    }

    /// Answers the photo that is being taken, unless that was done because it took too long.
    pub fn answer(&self, result: Result<Photo, String>) {
        let mut state = self.lock();
        if let Some(taken) = state.current.take() {
            state.answers.push_back(Answer::Photo(taken, result));
            self.changed.notify_all();
        }
    }

    pub fn fail(&self, why: String) {
        self.lock().fail(why);
        self.changed.notify_all();
    }

    pub fn end(&self) {
        self.lock().ended = true;
        self.changed.notify_all();
    }
}

/// For the thread that calls back.
impl Line {
    /// Calls back until the camera is dropped and every photo that was asked for is answered.
    /// `stuck` is called if a call to the camera takes too long.
    pub fn serve(&self, listener: Listener, stuck: impl Fn()) {
        let mut state = self.lock();
        loop {
            if state.due.is_some_and(|due| Instant::now() >= due) {
                state.due = None;
                state.fail(words::NO_ANSWER.into());
                stuck();
            }
            if state.closed || state.failed.is_some() {
                let why = state.failed.clone();
                let why = why.unwrap_or_else(|| words::CLOSED.into());
                while let Some(taken) = state.wanted.pop_front() {
                    let answer = Answer::Photo(taken, Err(why.clone()));
                    state.answers.push_back(answer);
                }
            }
            if let Some(answer) = state.answers.pop_front() {
                let closed = state.closed;
                drop(state);
                deliver(answer, &listener, closed);
                state = self.lock();
                continue;
            }
            let over = state.ended || state.failed.is_some();
            if state.closed && over && state.current.is_none() {
                return;
            }
            state = match state.due {
                Some(due) => self.wait(state, due.saturating_duration_since(Instant::now())),
                None => {
                    let woken = self.changed.wait(state);
                    woken.unwrap_or_else(PoisonError::into_inner)
                }
            };
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>, at_most: Duration) -> MutexGuard<'a, State> {
        let woken = self.changed.wait_timeout(state, at_most);
        woken.unwrap_or_else(PoisonError::into_inner).0
    }
}

/// Must be called without the lock: the user may ask for the next photo, or drop the camera.
fn deliver(answer: Answer, listener: &Listener, closed: bool) {
    // A panic in here is not ours, and must not cost the user the photos that follow.
    let _ = catch_unwind(AssertUnwindSafe(|| match answer {
        Answer::Photo(taken, result) => taken(result),
        // Nobody listens any more.
        _ if closed => {}
        Answer::Picture(jpeg) => listener(News::Picture(jpeg)),
        Answer::Failed(why) => listener(News::Failed(why)),
    }));
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
