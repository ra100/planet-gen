# CLAUDE.md

## Project Overview

Planet Gen is a GPU-accelerated procedural planet generator built with Rust + wgpu. It produces physically plausible planets with biomes, atmospheres, oceans, terrain, and shallow volumetric clouds from user-controlled parameters, with bounded tiled export up to 8K.

## Tech Stack

- **Language:** Rust
- **GPU:** wgpu (WebGPU API)
- **UI:** egui / eframe
- **Shaders:** WGSL (compute + fragment)
- **Build:** `cargo build` / `cargo run`
- **Browser build:** `trunk build --release` (WebGPU + WebAssembly, published to GitHub Pages)
- **Tests:** `cargo test --lib`

## Repository Structure

```
src/
  app.rs          — Main application, UI, parameter sliders
  preview.rs      — Preview renderer, uniforms, persistent-GPU field bindings
  pipeline_build.rs, pipeline_build.js — Compiles the planet's shader in the background: thread, or WebGPU's async call
  draft_view.rs   — Half-size drawing while the view moves on a slow GPU
  terrain_detail.rs — Fine terrain tiles for the part in view, added when zoomed in
  atmosphere.rs   — Sky tables: sunlight, multiple scattering and skylight for the preview shader
  aurora.rs       — Auroral ovals, height and colours from magnetic field, stellar wind and air
  air_layers.rs   — Thin layers high in the air: airglow, night-shining clouds, high dust, upper haze
  star.rs         — The star: temperature and size give color, light on the planet and size of the disk
  camera.rs       — Camera near the planet or far away, mirrors `look` in preview_cubemap.wgsl
  rivers.rs       — Drainage network of the whole planet: carves valleys, draws the river map
  rivers/inland.rs — Hollows below sea level far from the sea: lakes that spill over, dry basins
  rivers/mesh.rs  — Evenly scattered points that rivers run between, so that they follow no grid
  rivers/rain.rs  — Vapor that drifts from the sea with the weather simulation's winds: rain shadows, dry interiors
  rivers/glaciers.rs — Ice-age glaciers on that network: troughs, fjords, lakes, today's valley glaciers
  gullies.rs      — Fine ridges and gullies on an export's terrain, the same as on the preview's close-up tiles
  gases.rs        — Gas mix of the air: greenhouse, scale height, scattering, ozone, smog
  continents.rs   — Continents as blocks of crust that ride on the plates: their number, sizes and places
  mantle.rs       — Convection pattern below the plates: cuts plates from its flow, places plumes
  climate.rs      — Pressure scalings of circulation, temperature contrast and rain; mirrors climate.wgsl
  weather.rs      — Revisioned front/back cloud mass and geometry cubemaps
  cloud_synthesis.rs — Weather-system catalogue (cyclones, ridges, tropical cyclones) for cloud synthesis
  export.rs       — Tiled EXR export, including six-channel cloud reconstruction output
  bridge.rs       — Live link to Blender: local socket, small exports after every change (other end: `blender_addon/live.py`)
  web.rs          — Browser build (wasm32): WebGPU setup, loading/failure screen, downloads
  task.rs, storage.rs, exr_memory.rs, zip_store.rs — Platform split: background jobs, export files, web EXR/ZIP writers
  history.rs      — Undo/redo over whole planet settings; decides what an undo must rebuild
  share.rs        — Planet links (`#planet=`): settings that differ from the defaults, base64url JSON
  turntable.rs    — One turn of the planet as a looping PNG sequence
  ui/number_box.rs — Numbers that drag in small steps (finer with Ctrl) or open for typing
  planet.rs       — PlanetParams, DerivedProperties, physics model
  lib.rs          — Module declarations
  shaders/
    preview_cubemap.wgsl — Fragment shader: terrain, climate, bounded cloud volume
    weather_field.wgsl   — Cloud mass and geometry field generation
    cloud_density.wgsl   — Shared preview/export density definitions
    cloud_synthesis.wgsl — Shared weather systems, cloud regimes and resolution-free cloud detail
    cloud_export.wgsl    — Direct optical-depth and reconstruction-channel export
    cloud_column_mips.wgsl — Coarser levels of the view's cloud columns, for soft far shadows
    terrain_detail.wgsl  — Finishes a fine terrain tile: adds valleys and gullies, packs the heights
    gullies.wgsl         — Ridges and gullies that run downhill, shared by the fine tiles and the export
    water_edges.wgsl     — Edges of rivers and lakes from the coarse river map, shared by preview and export
    plate_motion.wgsl    — Plate lookup shared by preview and emission export; lava along boundaries
    rocky.wgsl           — Stagnant-lid crust (craters, basins, maria, volcanoes, dichotomy), regolith albedo, sulphur, magma, frost, Hapke light
blender_addon/    — Blender add-on: importer, `live.py` (follows the app), `cloud_bridge.py` (cloud detail)
web/index.html, Trunk.toml — Browser page built by trunk (see docs/WEB.md)
docs/
  research/       — Research documents (planetary science, GPU techniques)
  brainstorms/    — Requirements documents
  plans/          — Implementation plans (active plans for upcoming work)
Plans.md          — Master progress tracker across all phases
```

## Architecture

### Preview Pipeline

User parameters → `PlanetParams` → `DerivedProperties` (physics model) → revisioned `WeatherSnapshot` → persistent weather cubemaps + `PreviewUniforms` → fragment shader renders a lit sphere with:

- Continental structure (low-freq noise + domain warping)
- Multi-octave fBm terrain detail (8-12 octaves)
- Hadley cell atmospheric circulation → moisture
- Rain shadows from wind-terrain interaction
- Whittaker biome lookup (temperature × moisture)
- Altitude zonation (forest → alpine → rock → snow)
- Ocean and polar ice rendering
- Crater stamping
- Bounded ray-marched cloud volume, lighting, and surface shadows, read from cloud columns that a pass of their own (`fs_cloud_columns`) draws once per view

Cloud synthesis (`cloud_synthesis` strength, Clouds > Structure) rebuilds each column from the solver's fields plus synoptic systems and climatological regimes, with a probability coverage remap so 2K and 8K agree. Export repeats the weather sequence from an immutable snapshot at bounded field resolution. `clouds.exr` contains direct optical depth plus reconstruction channels; preview visibility and opacity do not affect export.

### Key Physical Models

- Frost line → planet type classification
- Continuous tectonics factor from Rayleigh number estimate
- Atmosphere strength from escape velocity + greenhouse feedback
- MMSN isolation mass for plausibility warnings
- Bimodal elevation (continental +0.3, oceanic -0.4)
- Circulation follows air pressure (`climate_*` in `climate.wgsl`, neutral at 1 bar): cell width, jets, contrast, rain; the ground (snow, ice, biomes, rivers) uses the same functions
- Cosmic shoreline atmospheric escape; no liquid water below the triple point (6.1 mbar)
- Stagnant-lid worlds: Pike crater morphometry, Neukum chronology, basins, maria, shields (`rocky.wgsl`)

### User Parameters

**Physics:** star distance (AU), temperature and size, mass (M_Earth), metallicity, axial tilt, rotation period, seed
**Visual overrides:** continental scale, water loss, river valleys, glaciers
**Surface history (AUTO = physics):** pressure, plate activity, crater age, maria, volcanoes, dust; dichotomy slider

## Workflow

### After completing implementation work

1. Update `Plans.md` — mark completed tasks with `cc:完了 [commit_hash]`
2. If a plan in `docs/plans/` is fully completed, set its frontmatter `status: completed`
3. Completed plan files can be deleted once their tasks are tracked in Plans.md

### Planning new features

1. Write requirements in `docs/brainstorms/`
2. Create implementation plan in `docs/plans/` with frontmatter (title, type, status, date, origin)
3. Add a new phase section to `Plans.md` linking to the plan

### Rust style

Rust follows the vendored Beautiful Rust skills in `.claude/skills/` (`rust-best-practices`, `rust-review`, `rust-port`; see `.claude/skills/BEAUTIFUL_RUST.md`). Their machine-checkable rules are lints in `Cargo.toml`: no `unwrap()` outside tests (use `?` or `expect("why")`), suppressions as `#[expect(lint, reason = "...")]`, and a `// SAFETY:` comment on every `unsafe` block.

### Credits

Every paper, book or project whose method, formula or measurements the code uses is listed in `CREDITS.md`, with what it is used for. Add new sources there in the same pull request, with a DOI checked against the publisher or Crossref. Check the license before adapting code from another project.

### Commits

Follow existing commit message style with gitmoji prefixes: ✨ feature, 🐛 fix, ♻️ refactor, 📋 plan, 📝 docs
