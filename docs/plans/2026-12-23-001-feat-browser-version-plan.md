---
title: Browser version on GitHub Pages
type: feat
status: active
date: 2026-12-23
origin: R in the PlanetGen project thread (2026-12-23): convert the app so it can be deployed as GitHub Pages and work fully in the browser; check WebGL, WebGPU, WebAssembly and other helpful technology
---

# Browser version on GitHub Pages

Technology choice, limits and code layout: [docs/WEB.md](../WEB.md)

## Requirements

- The app runs from a static host with no server: generate, preview, save, load and export.
- One codebase. The desktop app, its exports and its releases do not change.
- A browser that cannot run it says why.

## Steps

1. Make GPU readbacks and the export pipeline `async`; keep blocking wrappers for the desktop, tests and tools.
2. Replace threads, clocks, files, dialogs and the C++ EXR writer behind small platform modules.
3. Start eframe on a canvas with WebGPU and desktop-equal limits; show start failures, GPU loss and panics in the page.
4. Build with trunk; publish from `main` with GitHub Actions; lint the wasm target on pull requests.
5. Check on real GPUs in Chrome, Safari and Firefox.

## Not included

- WebGL fallback, WebAssembly threads, exports above 2K, installable offline app.
