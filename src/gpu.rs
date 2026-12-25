use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

#[cfg(test)]
use std::sync::{Condvar, Mutex};

#[cfg(test)]
static GPU_TEST_GATE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

#[cfg(test)]
struct GpuTestPermit;

#[cfg(test)]
impl GpuTestPermit {
    fn acquire() -> Self {
        let (lock, available) = &GPU_TEST_GATE;
        let mut in_use = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while *in_use {
            in_use = available
                .wait(in_use)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *in_use = true;
        Self
    }
}

#[cfg(test)]
impl Drop for GpuTestPermit {
    fn drop(&mut self) {
        let (lock, available) = &GPU_TEST_GATE;
        let mut in_use = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *in_use = false;
        available.notify_one();
    }
}

/// Holds the wgpu device, queue, and adapter info for the application lifetime.
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: wgpu::AdapterInfo,
    pub rgba16float_features: wgpu::TextureFormatFeatures,
    pub r16float_features: wgpu::TextureFormatFeatures,
    // Test-only: Vulkan is not reliable when independent test contexts overlap.
    #[cfg(test)]
    _test_permit: GpuTestPermit,
}

impl GpuContext {
    /// Initialize the GPU context. Call once at app startup.
    pub fn new() -> Result<Self, GpuError> {
        #[cfg(test)]
        let test_permit = GpuTestPermit::acquire();

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;

        let adapter_info = adapter.get_info();
        let rgba16float_features =
            adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
        let r16float_features = adapter.get_texture_format_features(wgpu::TextureFormat::R16Float);
        log::info!(
            "GPU adapter: {} ({:?})",
            adapter_info.name,
            adapter_info.backend
        );

        let required_features =
            adapter.features() & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("planet-gen"),
            required_features,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e: wgpu::RequestDeviceError| GpuError::DeviceRequest(e.to_string()))?;

        Ok(Self {
            device,
            queue,
            adapter_info,
            rgba16float_features,
            r16float_features,
            #[cfg(test)]
            _test_permit: test_permit,
        })
    }

    /// Borrow eframe's GPU allocation for the interactive application.
    pub fn from_eframe(render_state: &eframe::egui_wgpu::RenderState) -> Self {
        #[cfg(test)]
        let test_permit = GpuTestPermit::acquire();

        Self {
            device: render_state.device.clone(),
            queue: render_state.queue.clone(),
            adapter_info: render_state.adapter.get_info(),
            rgba16float_features: render_state
                .adapter
                .get_texture_format_features(wgpu::TextureFormat::Rgba16Float),
            r16float_features: render_state
                .adapter
                .get_texture_format_features(wgpu::TextureFormat::R16Float),
            #[cfg(test)]
            _test_permit: test_permit,
        }
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_info.name
    }
}

/// Why waiting for a GPU callback ended without its value.
#[derive(Debug, thiserror::Error)]
pub enum GpuWaitError {
    #[error("cancelled while waiting for the GPU")]
    Cancelled,
    #[error("GPU callback was dropped before it reported")]
    Disconnected,
    #[error("GPU poll failed: {0}")]
    Poll(String),
}

/// Waits for the value a `map_async` or `on_submitted_work_done` callback
/// sends through `receiver`.
///
/// Natively this drives the device: with a `cancel` flag it polls every
/// millisecond and stops once the flag is set, otherwise it blocks in
/// `poll(Wait)`. In the browser the callback only fires after control returns
/// to the event loop, so the future yields until it does; there is no way to
/// block there. Natively the future is always ready after one poll, so
/// `pollster::block_on` runs it without a real executor.
pub async fn wait_for_callback<T>(
    gpu: &GpuContext,
    receiver: futures_channel::oneshot::Receiver<T>,
    cancel: Option<&AtomicBool>,
) -> Result<T, GpuWaitError> {
    wait_for_callback_counted(gpu, receiver, cancel, &mut 0).await
}

/// [`wait_for_callback`] that adds the device polls it needed to `polls`
/// (always none in the browser, which polls by itself).
pub async fn wait_for_callback_counted<T>(
    gpu: &GpuContext,
    receiver: futures_channel::oneshot::Receiver<T>,
    cancel: Option<&AtomicBool>,
    polls: &mut u64,
) -> Result<T, GpuWaitError> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (gpu, polls);
        let value = receiver.await.map_err(|_| GpuWaitError::Disconnected)?;
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(GpuWaitError::Cancelled);
        }
        Ok(value)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut receiver = receiver;
        let Some(cancel) = cancel else {
            *polls += 1;
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|error| GpuWaitError::Poll(error.to_string()))?;
            return receiver
                .try_recv()
                .ok()
                .flatten()
                .ok_or(GpuWaitError::Disconnected);
        };
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(GpuWaitError::Cancelled);
            }
            match receiver.try_recv() {
                Ok(Some(value)) => return Ok(value),
                Ok(None) => {
                    *polls += 1;
                    gpu.device
                        .poll(wgpu::PollType::Poll)
                        .map_err(|error| GpuWaitError::Poll(error.to_string()))?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(futures_channel::oneshot::Canceled) => {
                    return Err(GpuWaitError::Disconnected);
                }
            }
        }
    }
}

/// Maps `slice` for reading and waits until it is mapped.
pub async fn map_read(
    gpu: &GpuContext,
    slice: wgpu::BufferSlice<'_>,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let (sender, receiver) = futures_channel::oneshot::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    wait_for_callback(gpu, receiver, cancel)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("buffer mapping failed: {error}"))
}

/// Submits `encoder` and waits until the queue has finished that work.
pub async fn submit_and_wait(
    gpu: &GpuContext,
    encoder: wgpu::CommandEncoder,
    cancel: Option<&AtomicBool>,
) -> Result<(), GpuWaitError> {
    gpu.queue.submit(Some(encoder.finish()));
    let (sender, receiver) = futures_channel::oneshot::channel();
    gpu.queue.on_submitted_work_done(move || {
        let _ = sender.send(());
    });
    wait_for_callback(gpu, receiver, cancel).await
}

/// Work handed to the GPU, timed until it is done. Natively the completion
/// only arrives while something polls the device.
pub struct SubmittedWork {
    submitted: web_time::Instant,
    /// Milliseconds the GPU took, or [`Self::RUNNING`].
    elapsed_ms: Arc<AtomicU32>,
}

impl SubmittedWork {
    const RUNNING: u32 = u32::MAX;

    /// Watches everything submitted to `queue` so far.
    pub fn new(queue: &wgpu::Queue) -> Self {
        let submitted = web_time::Instant::now();
        let elapsed_ms = Arc::new(AtomicU32::new(Self::RUNNING));
        let result = Arc::clone(&elapsed_ms);
        queue.on_submitted_work_done(move || {
            let elapsed = u32::try_from(submitted.elapsed().as_millis()).unwrap_or(Self::RUNNING);
            result.store(elapsed.min(Self::RUNNING - 1), Ordering::Relaxed);
        });
        Self {
            submitted,
            elapsed_ms,
        }
    }

    pub fn submitted(&self) -> web_time::Instant {
        self.submitted
    }

    /// How long the work took, `None` while it runs.
    pub fn elapsed(&self) -> Option<Duration> {
        match self.elapsed_ms.load(Ordering::Relaxed) {
            Self::RUNNING => None,
            elapsed => Some(Duration::from_millis(u64::from(elapsed))),
        }
    }

    /// Work that finished after `elapsed`, or still runs.
    #[cfg(test)]
    pub(crate) fn fake(submitted: web_time::Instant, elapsed: Option<Duration>) -> Self {
        let elapsed = elapsed.map_or(Self::RUNNING, |elapsed| elapsed.as_millis() as u32);
        Self {
            submitted,
            elapsed_ms: Arc::new(AtomicU32::new(elapsed)),
        }
    }
}

/// Shared GPU context wrapped in Arc for use across the app.
pub type SharedGpuContext = Arc<GpuContext>;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("no suitable GPU adapter found")]
    NoAdapter,
    #[error("failed to request GPU device: {0}")]
    DeviceRequest(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gpu_context_initializes() {
        let ctx = GpuContext::new().expect("GPU context should initialize");
        let name = ctx.adapter_name();
        assert!(!name.is_empty(), "adapter name should not be empty");
        println!("GPU adapter: {name}");
    }
}
