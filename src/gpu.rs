use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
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

/// What [`PassTimer`] needs, requested wherever the adapter has it.
const TIMING: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY;

/// eframe's `setup` with a device that can time its render passes, where the
/// adapter allows it.
pub fn with_pass_timing(
    mut setup: eframe::egui_wgpu::WgpuSetupCreateNew,
) -> eframe::egui_wgpu::WgpuSetupCreateNew {
    let describe = setup.device_descriptor;
    setup.device_descriptor = Arc::new(move |adapter| {
        let mut descriptor = describe(adapter);
        descriptor.required_features |= adapter.features() & TIMING;
        descriptor
    });
    setup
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

        let required_features = adapter.features()
            & (wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES | TIMING);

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

/// What is known about finished GPU work.
#[derive(Debug, Clone, Copy)]
struct Finished {
    /// From handing the work over until its end was noticed. Ends are only
    /// noticed once per screen refresh, up to three refreshes late.
    noticed_after: Duration,
    /// From the GPU's own clock.
    gpu_time: Option<Duration>,
}

/// Work handed to the GPU, timed until it is done. Natively the completion
/// only arrives while something polls the device.
pub struct SubmittedWork {
    submitted: web_time::Instant,
    finished: Arc<OnceLock<Finished>>,
}

impl SubmittedWork {
    /// Watches everything submitted to `queue` so far.
    pub fn new(queue: &wgpu::Queue) -> Self {
        let (work, finish) = Self::start();
        queue.on_submitted_work_done(move || finish(None));
        work
    }

    /// Watches submitted work whose commands included `timer`.
    pub fn timed(timer: PassTimer) -> Self {
        let (work, finish) = Self::start();
        timer.read(finish);
        work
    }

    /// The work, and what to call with its GPU time once it is done.
    fn start() -> (Self, impl FnOnce(Option<Duration>) + Send + 'static) {
        let submitted = web_time::Instant::now();
        let finished = Arc::new(OnceLock::new());
        let result = Arc::clone(&finished);
        let finish = move |gpu_time| {
            let _ = result.set(Finished {
                noticed_after: submitted.elapsed(),
                gpu_time,
            });
        };
        let work = Self {
            submitted,
            finished,
        };
        (work, finish)
    }

    pub fn submitted(&self) -> web_time::Instant {
        self.submitted
    }

    /// How long it took until the work was seen to be done, `None` while it
    /// runs. Longer than the work itself: see [`Self::gpu_time`].
    pub fn elapsed(&self) -> Option<Duration> {
        self.finished.get().map(|finished| finished.noticed_after)
    }

    /// How long the GPU was busy with the timed pass, `None` while it runs and
    /// for work without a [`PassTimer`].
    pub fn gpu_time(&self) -> Option<Duration> {
        self.finished.get().and_then(|finished| finished.gpu_time)
    }

    /// Work seen to be done after `elapsed`, or still running.
    #[cfg(test)]
    pub(crate) fn fake(
        submitted: web_time::Instant,
        elapsed: Option<Duration>,
        gpu_time: Option<Duration>,
    ) -> Self {
        let finished = elapsed.map(|noticed_after| Finished {
            noticed_after,
            gpu_time,
        });
        Self {
            submitted,
            finished: Arc::new(finished.map_or_else(OnceLock::new, OnceLock::from)),
        }
    }
}

/// Measures a render pass, or several in a row, with the GPU's own clock.
pub struct PassTimer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Nanoseconds per tick.
    period: f32,
}

impl PassTimer {
    /// Bytes of the two timestamps, at the beginning and the end of the pass.
    const SIZE: u64 = 2 * wgpu::QUERY_SIZE as u64;

    /// `None` on a device without timestamp queries.
    pub fn new(gpu: &GpuContext) -> Option<Self> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return None;
        }
        let buffer = |label, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: Self::SIZE,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(
                "pass timer timestamps",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: buffer(
                "pass timer readback",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            period: gpu.queue.get_timestamp_period(),
        })
    }

    /// For the descriptor of the pass to measure.
    pub fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    /// For the first of several passes to measure together.
    pub fn writes_beginning(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            end_of_pass_write_index: None,
            ..self.writes()
        }
    }

    /// For the last of several passes to measure together.
    pub fn writes_end(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            beginning_of_pass_write_index: None,
            ..self.writes()
        }
    }

    /// Fetches the timestamps, after the pass and before the submit.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, Self::SIZE);
    }

    /// Calls `finish` with the time of the pass once the GPU is done, or with
    /// `None` if the timestamps make no sense.
    fn read(self, finish: impl FnOnce(Option<Duration>) + Send + 'static) {
        let Self {
            readback, period, ..
        } = self;
        let mapped = readback.clone();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let gpu_time = result.ok().and_then(|()| {
                    let bytes = mapped.slice(..).get_mapped_range();
                    let ticks: [u64; 2] = bytemuck::pod_read_unaligned(&bytes);
                    ticks_to_time(ticks, period)
                });
                finish(gpu_time);
            });
    }
}

/// Time between two timestamps. `None` when the clock did not advance: WebGPU
/// allows it to restart, and some drivers only report zeros.
fn ticks_to_time([begin, end]: [u64; 2], period: f32) -> Option<Duration> {
    let ticks = end.checked_sub(begin).filter(|&ticks| ticks > 0)?;
    Some(Duration::from_nanos(
        (ticks as f64 * f64::from(period)) as u64,
    ))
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

    #[test]
    fn timestamps_become_time_unless_the_clock_stood_still_or_restarted() {
        let time = |ticks| ticks_to_time(ticks, 32.0);
        assert_eq!(time([1_000, 501_000]), Some(Duration::from_millis(16)));
        assert_eq!(time([7, 7]), None);
        assert_eq!(time([9, 3]), None);
    }

    #[test]
    fn a_timed_pass_reports_less_time_than_until_it_was_noticed() {
        let gpu = GpuContext::new().expect("GPU context should initialize");
        let Some(timer) = PassTimer::new(&gpu) else {
            println!("no timestamp queries here");
            return;
        };
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("timed target"),
            size: wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("timed pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: Some(timer.writes()),
            occlusion_query_set: None,
        }));
        timer.resolve(&mut encoder);
        gpu.queue.submit(Some(encoder.finish()));
        let work = SubmittedWork::timed(timer);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device should finish the pass");
        let noticed_after = work.elapsed().expect("the pass is done");
        let gpu_time = work.gpu_time().expect("the pass was timed");
        assert!(gpu_time <= noticed_after, "{gpu_time:?} {noticed_after:?}");
    }
}
