//! Pipelines that compile while the app keeps running. The planet's shader
//! takes a driver many seconds the first time, during which the desktop window
//! stayed blank and Chrome froze.
//!
//! On the desktop a thread waits for the driver. In the browser
//! `pipeline_build.js` turns the calls into WebGPU's asynchronous ones, which
//! wgpu does not offer.

#[cfg(not(target_arch = "wasm32"))]
pub struct PipelineBuild(std::thread::JoinHandle<wgpu::RenderPipeline>);

#[cfg(not(target_arch = "wasm32"))]
impl PipelineBuild {
    /// Runs `build`, which creates one pipeline, in the background.
    pub fn start(build: impl FnOnce() -> wgpu::RenderPipeline + Send + 'static) -> Self {
        Self(std::thread::spawn(build))
    }

    /// Whether [`Self::finish`] returns at once.
    pub fn is_ready(&self) -> bool {
        self.0.is_finished()
    }

    /// The pipeline, after waiting for it if necessary.
    pub fn finish(self) -> wgpu::RenderPipeline {
        self.0
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}

#[cfg(target_arch = "wasm32")]
pub struct PipelineBuild {
    pipeline: wgpu::RenderPipeline,
    ticket: u32,
}

#[cfg(target_arch = "wasm32")]
impl PipelineBuild {
    /// Runs `build`, which creates one pipeline, in the background.
    pub fn start(build: impl FnOnce() -> wgpu::RenderPipeline + 'static) -> Self {
        let ticket = js::begin();
        let pipeline = build();
        js::end();
        Self { pipeline, ticket }
    }

    /// Whether the pipeline can be drawn with. Replaces the page with the
    /// reason if the browser could not compile it.
    pub fn is_ready(&self) -> bool {
        if let Some(reason) = js::failure(self.ticket) {
            crate::web::show_failure(&format!(
                "The browser could not compile the planet's shader. It reported: {reason}"
            ));
        }
        js::is_ready(self.ticket)
    }

    /// The pipeline. A browser page cannot wait, so call this only once
    /// [`Self::is_ready`]: before that, drawing with it fails.
    pub fn finish(self) -> wgpu::RenderPipeline {
        self.pipeline
    }
}

#[cfg(target_arch = "wasm32")]
mod js {
    use wasm_bindgen::prelude::wasm_bindgen;

    #[wasm_bindgen(module = "/src/pipeline_build.js")]
    extern "C" {
        /// Until [`end`], a new render pipeline compiles in the background.
        pub fn begin() -> u32;
        pub fn end();
        #[wasm_bindgen(js_name = isReady)]
        pub fn is_ready(ticket: u32) -> bool;
        pub fn failure(ticket: u32) -> Option<String>;
    }
}
