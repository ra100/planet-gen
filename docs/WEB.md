# Browser version

The desktop app also builds as a static web page: the same Rust code compiled to WebAssembly, with all GPU work running through WebGPU. [`.github/workflows/pages.yml`](../.github/workflows/pages.yml) builds it for every pull request and publishes `main` to <https://ra100.github.io/planet-gen/>.

Publishing needs one repository setting, once: **Settings > Pages > Build and deployment > Source: GitHub Actions**.

## Build it yourself

```
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
trunk serve --release          # http://localhost:8080
trunk build --release          # static site in dist/
```

No OpenEXR install is needed. The site uses relative URLs, so `dist/` works from any folder of any static host. WebGPU needs HTTPS or `localhost`.

## Technology

| Choice | Why |
| --- | --- |
| **WebGPU**, no WebGL fallback | Plates, terrain, weather and every export map are compute shaders writing storage buffers and textures. WebGL 2 has neither, so a fallback would be a second renderer. The WGSL shaders run unchanged |
| **WebAssembly** (`wasm32-unknown-unknown`) | One codebase; eframe, egui and wgpu support it directly |
| **No WebAssembly threads** | They need `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy` response headers, which GitHub Pages cannot set. CPU work runs in 30 ms slices on the main thread instead (`src/task.rs`) |
| **trunk** | Builds the page, runs `wasm-bindgen` and `wasm-opt`, and names files by content hash |
| **`exr` crate** | Pure-Rust OpenEXR writer (`src/exr_memory.rs`); the desktop keeps the C++ library, which cannot be built for this target |

## Browsers

From the WebGPU working group's [implementation status](https://github.com/gpuweb/gpuweb/wiki/Implementation-Status) (November 2026):

- Chrome and Edge on Windows, macOS and ChromeOS, and on most Android 12+ phones. On Linux by default with recent Intel GPUs, and NVIDIA under Wayland; otherwise start Chrome with `--enable-unsafe-webgpu --enable-features=Vulkan`.
- Safari 26 on macOS, iOS and iPadOS.
- Firefox on Windows and on Apple Silicon Macs. Linux only in Nightly.

Without WebGPU the page says so and links to the desktop app.

## Differences from the desktop app

- **Export** offers 1K and 2K and downloads one ZIP. Files are assembled in memory, and WebAssembly has 4 GB of it, so 4K to 16K stay on the desktop.
- **Save** downloads the planet's JSON file; **Load** opens the browser's file picker. The files are the same on both. You can also drop a planet file onto the page. **Save image** downloads the view as a PNG.
- **Turntable** offers 512 and 1K frames and downloads them as one ZIP, because the frames stay in memory until then.
- `#planet=…` opens a shared planet: the settings that differ from the defaults, as base64url JSON (`src/share.rs`). COPY LINK writes these links. Changing a default in `PlanetFile` changes what older links show, just as it does for older files.
- `?preview=low|medium|high` sets the starting preview quality. Low helps on weak GPUs. A size in pixels (256, 512, 768, 1024 or 2048) works too.

## Shader compile time

Chrome compiles pipelines in its GPU process and kills that process when one compilation runs for about 30 seconds; the page then loses its GPU device. Its shader compiler inlines every call and unrolls loops with small fixed bounds, so nested helper calls inside such loops multiply. Desktop drivers cope with code that never finishes compiling in a browser.

- Compute shared values once before a loop instead of in the helpers it calls (`Catalyst` in `weather_field.wgsl`).
- Keep alternatives that never run together in separate pipelines. `PreviewRenderer` builds one per view, on first use (`VIEW` in `preview_cubemap.wgsl`).
- The planet's shader compiles in the background (`src/pipeline_build.rs`). wgpu only has the blocking call, so `src/pipeline_build.js` replaces `createRenderPipeline` by `createRenderPipelineAsync` for it and puts the finished pipeline in place when it is first used. Compute pipelines still compile through the blocking call, so keep them small.
- The console's "pipelines ready" time does not include compilation. Time `createComputePipelineAsync` in the browser instead.

## How the code is split

GPU readbacks are `async` everywhere, because a browser page cannot block. The desktop wraps them in `pollster::block_on`. The rest of the platform split sits in a few modules:

- `src/web.rs` — WebGPU setup, loading and failure screen, downloads
- `src/pipeline_build.rs` — shaders that compile in the background
- `src/task.rs` — background jobs: threads on the desktop, browser tasks on the web
- `src/storage.rs` — export files: disk and mmap on the desktop, memory on the web
- `src/exr_memory.rs`, `src/zip_store.rs` — EXR and ZIP writers for the web

`cargo clippy --target wasm32-unknown-unknown --lib --bin planet-gen` checks the browser code without building the page.
