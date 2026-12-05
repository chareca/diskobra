//! Work on a thread, so that the interface never waits.

use eframe::egui::Context;
use engine::Progress;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub struct Task<T> {
    pub progress: Arc<Progress>,
    result: Receiver<T>,
}

/// Asks for a new frame when the thread ends, also after a panic.
struct Wake(Context);

impl Drop for Wake {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

impl<T: Send + 'static> Task<T> {
    pub fn start(ctx: &Context, work: impl FnOnce(&Progress) -> T + Send + 'static) -> Self {
        let (send, result) = channel();
        let progress = Arc::new(Progress::default());
        let (wake, shared) = (Wake(ctx.clone()), progress.clone());
        std::thread::spawn(move || {
            let _wake = wake;
            let send = send;
            // If the interface dropped the task, it does not need the result.
            let _ = send.send(work(&shared));
        });
        Self { progress, result }
    }

    /// `None`: not ready. `Some(None)`: the thread had a panic.
    pub fn poll(&self) -> Option<Option<T>> {
        match self.result.try_recv() {
            Ok(value) => Some(Some(value)),
            Err(TryRecvError::Disconnected) => Some(None),
            Err(TryRecvError::Empty) => None,
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Relaxed);
    }
}

/// A result that the interface asks for when it shows it.
#[derive(Default)]
pub enum Lazy<T> {
    #[default]
    Idle,
    Loading(Task<T>),
    Ready(T),
    Failed,
}

impl<T: Send + 'static> Lazy<T> {
    /// True if the state changed.
    pub fn poll(&mut self) -> bool {
        let Self::Loading(task) = self else { return false };
        let Some(result) = task.poll() else { return false };
        *self = result.map_or(Self::Failed, Self::Ready);
        true
    }

    /// Cancels the task. A ready result stays.
    pub fn stop(&mut self) {
        if matches!(self, Self::Loading(_)) {
            *self = Self::Idle;
        }
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }
}
