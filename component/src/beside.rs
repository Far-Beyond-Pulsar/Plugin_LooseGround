//! Work that a job does beside the frames.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

/// How long work waits that is asked for again because its job panicked: what made it panic may
/// still be there.
pub(crate) const TRY_AGAIN: Duration = Duration::from_secs(2);

/// A job that is going on, and where it puts what it made.
pub(crate) struct Beside<T>(Arc<Mutex<Option<T>>>);

/// What a job came back with.
pub(crate) enum Came<T> {
    NotYet,
    With(T),
    /// It panicked, and what it was given is lost. The pool it ran on has reported that.
    Lost,
}

impl<T: Send + 'static> Beside<T> {
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let back = Arc::new(Mutex::new(None));
        let own = back.clone();
        // The background pool, not the global one, which the game's tick waits on.
        editor_task_queue::pools::spawn_background(move || {
            let made = work();
            *own.lock() = Some(made);
        });
        Self(back)
    }

    pub fn take(&self) -> Came<T> {
        // Asked for first: a job that ends in between has put its work there by then.
        let has_ended = Arc::strong_count(&self.0) == 1;
        match self.0.lock().take() {
            Some(made) => Came::With(made),
            None if has_ended => Came::Lost,
            None => Came::NotYet,
        }
    }
}
