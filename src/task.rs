//! Result slots for work that the app collects on a later frame.
//!
//! [`Pending::spawn`] is for GPU work that reads data back to the CPU.
//!
//! Natively the work blocks until the GPU is done, so a [`Pending`] is ready
//! as soon as it is created and the app continues in the same frame. In the
//! browser a readback only completes after control returns to the event loop,
//! so the future runs as a local task and the app picks up its result on a
//! later frame. [`Pending::compute`] is for long CPU work: a thread natively,
//! the same local task in the browser.

use std::cell::RefCell;
use std::future::Future;
use std::pin::pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::task::Poll;

pub struct Pending<T> {
    slot: Rc<RefCell<Option<T>>>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<std::sync::mpsc::Receiver<T>>,
    /// Held as long as somebody waits for the result, see [`while_wanted`].
    _wanted: Arc<()>,
}

impl<T: 'static> Pending<T> {
    /// Runs `work`; `ctx` is repainted when it finishes so the app can collect
    /// the result without polling every frame.
    pub fn spawn(ctx: &egui::Context, work: impl Future<Output = T> + 'static) -> Self {
        let slot = Rc::new(RefCell::new(None));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = ctx;
            *slot.borrow_mut() = Some(pollster::block_on(work));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let result = Rc::clone(&slot);
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let value = work.await;
                *result.borrow_mut() = Some(value);
                ctx.request_repaint();
            });
        }
        Self {
            slot,
            #[cfg(not(target_arch = "wasm32"))]
            thread: None,
            _wanted: Arc::default(),
        }
    }

    /// Like [`Pending::spawn`], but off the UI thread. Dropping the `Pending`
    /// ends the work at its next pause (see [`Pacer`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn compute(ctx: &egui::Context, work: impl Future<Output = T> + Send + 'static) -> Self
    where
        T: Send,
    {
        let (sender, receiver) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let wanted = Arc::new(());
        let work = while_wanted(Arc::downgrade(&wanted), work);
        std::thread::spawn(move || {
            if let Some(result) = pollster::block_on(work)
                && sender.send(result).is_ok()
            {
                ctx.request_repaint();
            }
        });
        Self {
            slot: Rc::default(),
            thread: Some(receiver),
            _wanted: wanted,
        }
    }

    /// Like [`Pending::spawn`], but dropping the `Pending` ends the work at its
    /// next pause. The browser build has no threads, so `work` has to pause
    /// often enough (see [`Pacer`]).
    #[cfg(target_arch = "wasm32")]
    pub fn compute(ctx: &egui::Context, work: impl Future<Output = T> + 'static) -> Self {
        let slot = Rc::new(RefCell::new(None));
        let result = Rc::clone(&slot);
        let ctx = ctx.clone();
        let wanted = Arc::new(());
        let work = while_wanted(Arc::downgrade(&wanted), work);
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(value) = work.await {
                *result.borrow_mut() = Some(value);
                ctx.request_repaint();
            }
        });
        Self {
            slot,
            _wanted: wanted,
        }
    }

    /// The result, once the work has finished; `None` while it is running.
    pub fn take(&self) -> Option<T> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(thread) = &self.thread {
            return thread.try_recv().ok();
        }
        self.slot.borrow_mut().take()
    }
}

/// Goes on with `work` from pause to pause, and gives up with `None` once nobody
/// holds `wanted` any more.
async fn while_wanted<T>(wanted: Weak<()>, work: impl Future<Output = T>) -> Option<T> {
    let mut work = pin!(work);
    std::future::poll_fn(|context| {
        if wanted.strong_count() == 0 {
            return Poll::Ready(None);
        }
        work.as_mut().poll(context).map(Some)
    })
    .await
}

/// Keeps long CPU loops from freezing the browser tab. Natively the work already
/// runs on its own thread, and a pause only lets it end early when nobody waits
/// for it any more.
#[derive(Default)]
pub struct Pacer {
    progress: Progress,
    #[cfg(target_arch = "wasm32")]
    last_pause: Option<web_time::Instant>,
}

/// How much of a long computation is done. Clones share it.
#[derive(Clone, Default)]
pub struct Progress(Arc<AtomicU32>);

impl Progress {
    /// From 0 to 1.
    pub fn share(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

impl Pacer {
    /// A pacer whose loop tells `progress` how far it has come.
    pub fn reporting_to(progress: Progress) -> Self {
        Self {
            progress,
            #[cfg(target_arch = "wasm32")]
            last_pause: None,
        }
    }

    /// Reports that this share of the work is done, from 0 to 1.
    pub fn reached(&self, share: f32) {
        self.progress.0.store(share.to_bits(), Ordering::Relaxed);
    }

    /// Lets the browser draw and handle input when the loop has kept it
    /// waiting for a while.
    pub async fn pause_if_due(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut paused = false;
            std::future::poll_fn(|context| {
                if std::mem::replace(&mut paused, true) {
                    return Poll::Ready(());
                }
                context.waker().wake_by_ref();
                Poll::Pending
            })
            .await;
        }
        #[cfg(target_arch = "wasm32")]
        {
            const BUSY: std::time::Duration = std::time::Duration::from_millis(30);
            let last_pause = self.last_pause.get_or_insert_with(web_time::Instant::now);
            if last_pause.elapsed() >= BUSY {
                crate::web::next_task().await;
                self.last_pause = Some(web_time::Instant::now());
            }
        }
    }
}

/// Does `work` for every item and returns the results in order: on all CPU cores
/// natively, one after the other with pauses in the browser, which has no
/// threads. An item should take a few milliseconds.
pub async fn for_all<I: Send, T: Send>(
    items: Vec<I>,
    pacer: &mut Pacer,
    work: impl Fn(I) -> T + Sync,
) -> Vec<T> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut results = Vec::with_capacity(items.len());
        for item in items {
            pacer.pause_if_due().await;
            results.push(work(item));
        }
        results
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        pacer.pause_if_due().await;
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(items.len());
        let queue = std::sync::Mutex::new(items.into_iter().enumerate());
        let next = || queue.lock().expect("taking an item does not panic").next();
        let mut results: Vec<(usize, T)> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut done = Vec::new();
                        while let Some((index, item)) = next() {
                            done.push((index, work(item)));
                        }
                        done
                    })
                })
                .collect();
            threads
                .into_iter()
                .flat_map(|thread| thread.join().expect("the work does not panic"))
                .collect()
        });
        results.sort_unstable_by_key(|&(index, _)| index);
        results.into_iter().map(|(_, result)| result).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_computation_ends_it_at_its_next_pause() {
        let (sender, steps) = std::sync::mpsc::channel();
        let endless = async move {
            let mut pacer = Pacer::default();
            while sender.send(()).is_ok() {
                pacer.pause_if_due().await;
            }
        };
        let pending = Pending::compute(&egui::Context::default(), endless);
        steps.recv().expect("the work has started");
        drop(pending);
        // The iterator ends once the work, and the sender with it, is gone.
        steps.iter().for_each(drop);
    }

    #[test]
    fn a_computation_that_somebody_waits_for_finishes() {
        let work = async {
            let mut pacer = Pacer::default();
            for_all((0..100).collect(), &mut pacer, |item| item * 2).await
        };
        let pending = Pending::compute(&egui::Context::default(), work);
        let result = loop {
            if let Some(result) = pending.take() {
                break result;
            }
            std::thread::yield_now();
        };
        assert_eq!(result, (0..100).map(|item| item * 2).collect::<Vec<i32>>());
    }
}
