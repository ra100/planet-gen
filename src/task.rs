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
use std::rc::Rc;

pub struct Pending<T> {
    slot: Rc<RefCell<Option<T>>>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<std::sync::mpsc::Receiver<T>>,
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
        }
    }

    /// Like [`Pending::spawn`], but off the UI thread. Dropping the `Pending`
    /// discards the result.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn compute(ctx: &egui::Context, work: impl Future<Output = T> + Send + 'static) -> Self
    where
        T: Send,
    {
        let (sender, receiver) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Nobody listens any more when the result has gone out of date.
            if sender.send(pollster::block_on(work)).is_ok() {
                ctx.request_repaint();
            }
        });
        Self {
            slot: Rc::default(),
            thread: Some(receiver),
        }
    }

    /// Like [`Pending::spawn`]: the browser build has no threads, so `work`
    /// has to pause often enough (see [`Pacer`]).
    #[cfg(target_arch = "wasm32")]
    pub fn compute(ctx: &egui::Context, work: impl Future<Output = T> + 'static) -> Self {
        Self::spawn(ctx, work)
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

/// Keeps long CPU loops from freezing the browser tab. Natively a no-op: the
/// work already runs on its own thread there.
#[derive(Default)]
pub struct Pacer {
    #[cfg(target_arch = "wasm32")]
    last_pause: Option<web_time::Instant>,
}

impl Pacer {
    /// Lets the browser draw and handle input when the loop has kept it
    /// waiting for a while.
    pub async fn pause_if_due(&mut self) {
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
