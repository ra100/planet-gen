# Planet Gen Plans.md

作成日: 2026-03-29
Requirements: [docs/brainstorms/2026-03-29-planet-gen-requirements.md](docs/brainstorms/2026-03-29-planet-gen-requirements.md)

---

## Completed Phases (archived)

| Phase | Summary | Tasks | Final commit |
|-------|---------|-------|-------------|
| 1 | Project scaffold & GPU hello world | 4/4 | [516a8d7] |
| 2 | Cube-sphere & noise generation | 4/4 | [6b2f515] |
| 3 | Planet physics & parameter derivation | 4/4 | [a061118] |
| 3.5 | Terrain & preview fixes | 5/5 | [de1d3f6] |
| 4 | Biome & surface generation | 9/9 | [c0df99d] |
| 4.5 | Research alignment fixes | 6/6 | [1112a72] |
| 4.6 | Physics-driven terrain & climate (Hadley, rain shadow, domain warp) | 4/4 | [d8d7bd3] |
| 4.7 | Visual control parameters (continental scale, water loss) | 4/4 | [d8d7bd3] |
| 4.8 | Tectonic plate-driven terrain (Voronoi, boundary classification) | 5/5 | [4c93ee5] |
| 5 | Tiled full-resolution generation & 8K EXR export | 7/7 | [d8d7bd3] |
| 5.5 | Preview interaction & visual enhancements (zoom, Mie scattering) | 9/9 | [c56a543] |
| 5.6 | Cloud layer (Schneider remap, Beer-Lambert, cyclone storms) | 9/9 | [da89ff5] |
| 5.7 | Starfield, city lights & star color | 5/5 | [a83332d] |
| 5.8 | Visual polish & layer toggle system (5/6 done) | 5/6 | [b48cd68] |
| 5.9 | Pure noise terrain rebuild | 5/5 | [6d96e4b] |
| 5.10 | Biome rendering refinement | 5/5 | [c2f23e1] |
| 5.11 | UI refactor & equirectangular export | 4/4 | [74339e7] |
| 5.12 | Multi-pass GPU plate terrain (JFA distance fields) | 10/10 | [d017196] |
| 5.13 | Wire continent controls to pipeline | 5/5 | [f0b2a06] |
| 5.14 | Terrain variety, 12-biome system, regional climate, ocean currents | 6/6 | [ba19f5f] |
| 8.5 | Performance (benchmark, progressive erosion, moisture-weighted) | 6/6 | [edb3904] |
| 6.0–6.3 | HEALPix orogen port | Archived to branch `archive/healpix-orogen` | [1aac311] reverted |
| 5.15 | Cloud layer overhaul (types, layers, storms, wind model) | 11/11 | [da89ff5] |
| 5.16 | Cloud & wind quality pass (coverage, detail, seasonal, föhn) | 8/8 | [b48cd68] |
| 5.17 | GPU cloud advection (semi-Lagrangian, source/sink) | 6/6 | [ae73bb0] |
| 5.18 | Pressure-based wind model (continentality, pressure, Coriolis) | 7/7 | [09637ba] |
| 5.19 | Climate model refinement (Kaspi-Showman, ExoPlaSim, monsoon) | 7/7 | [4e2d088] |
| 5.20 | Wind-shaped cloud system (streamline warp, continentality modulation) | 6/6 | [49051bd] |

**Total completed: ~165 tasks across 28 phases**

---

## Open tasks from completed phases

| Task | 内容 | Status |
|------|------|--------|
| 5.8.2 | Export cloud + night light layers as textures | cc:完了 [9ed788c] |
| 8a.7 | Performance + visual comparison: screenshot comparison and docs/research/ update | cc:完了 [9ed788c] |

---

## Phase 5.21: Unified Wind Pipeline

Replace dual wind models (analytical per-pixel + GPU cubemap) with a single cubemap wind source for all effects. Currently the GPU computes a pressure-derived wind field (~160ms) but only the continentality channel is used — the actual wind vectors are wasted. This phase wires the cubemap wind into moisture, clouds, and currents for physically consistent wind everywhere.

Plan: [docs/plans/2026-04-06-unified-wind-pipeline.md](docs/plans/2026-04-06-unified-wind-pipeline.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 5.21.1 | `sample_wind_tangent(pos)` helper with auto-fallback | Helper compiles, cubemap when ON, analytical when OFF | Phase 5.20 | cc:完了 |
| 5.21.2 | Wire cubemap wind into moisture rain shadow | Rain shadows follow pressure wind | 5.21.1 | cc:完了 |
| 5.21.3 | Wire cubemap wind into orographic clouds | Mountain clouds follow pressure wind | 5.21.2 | cc:完了 |
| 5.21.4 | Wire cubemap wind into ocean currents (Ekman transport) | Currents use wind-derived east direction | 5.21.3 | cc:完了 |
| 5.21.5 | Merge debug views 14+18 into single Wind view | One view, cubemap when ON, analytical when OFF | 5.21.4 | cc:完了 |
| 5.21.6 | Remove CloudAdvectionPipeline + cloud_advect.wgsl, fix sweep.rs | Build succeeds, ~430 lines removed | 5.21.5 | cc:完了 |
| 5.21.7 | Build + test validation | 42 tests pass, runtime shader compiles | 5.21.6 | cc:完了 |

---

## Phase 5.22: Terrain-Aware Wind

Reintroduce continent/mountain effects on wind WITHOUT coastline ghosting. Uses the wobble mechanism (shift cell boundary latitude) instead of direct wind vector modification. Terrain influence flows through the existing `lat_deg + wobble` path — broad, gradual, no sharp edges.

Plan: [docs/plans/2026-04-07-terrain-aware-wind.md](docs/plans/2026-04-07-terrain-aware-wind.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 5.22.1 | Continental wobble: `cont * 5° * season_factor` shifts cell boundaries poleward over continents in summer | Cell boundaries shift over large continents. No ghosting | Phase 5.21 | cc:完了 |
| 5.22.2 | Elevation wobble: `smooth_step(0.10, 0.25, elev) * 3°` for mountains >3km | Cell boundaries deflect around major ranges | 5.22.1 | cc:完了 |
| 5.22.3 | Mountain speed boost: `1 + smooth_step(0.08, 0.20, elev) * 0.3` | Faster wind near high terrain | 5.22.2 | cc:完了 |
| 5.22.4 | Build + test validation | 42 tests pass, runtime verified | 5.22.3 | cc:完了 |

---

## Phase 5.23: Shallow Volumetric Clouds

Plan: [docs/plans/2026-07-10-001-feat-shallow-volumetric-clouds-plan.md](docs/plans/2026-07-10-001-feat-shallow-volumetric-clouds-plan.md)

| Unit | 内容 | Status |
|------|------|--------|
| U8 | Dependency migration baseline | cc:完了 [929bfed] |
| U1 | Unified GPU presentation | cc:完了 [c201739] |
| U2 | GPU-resident dynamics textures | cc:完了 [929bfed] |
| U9 | Diagnostic cloud mass and geometry | cc:完了 [e239a13] (test support [6daff58]) |
| U10 | Atomic expanded weather fields | cc:完了 [e239a13] (test support [6daff58]) |
| U13 | Broad existing cloud-family density | cc:完了 [e239a13] (test support [6daff58]) |
| U12 | Activated moisture spin-up | cc:完了 [d9e9e29] (always-on bounded 128²/16-pass spin-up; transport diagnostic verified 1.6688% total drift and +0.0070 downwind condensate-centroid redistribution) |
| U14 | Marine forcing integrated into spin-up and regime diagnosis | cc:完了 [07f4e5d] (marine decks/trade cumulus, coast continuity, coverage response, and seams validated) |
| U15 | Weather wind-scale and convective/anvil organization | cc:完了 [e1b260d] (release-518 authoritative 512px shear `.10` production plume run passed all frozen Wind 1/2 ownership gates; L2/L1 `1.70325..2.36816`, B2/B1 `1.02871..1.06631`, S2/S1 `.84076..1.06981`.) |
| U3 | Shared shallow-volume density and ray marching | cc:完了 [e1b260d] (release-518 authoritative 512px local jitter run passed the low/deep isotropic identity and high-only local symmetric dominant-octave gates.) |
| U16 | Land-profile segment integration and approved `.990` topology bound | cc:完了 [d8c7de5] (QA-020 implemented and validated: GPU oracle, native, U3/U14/U15, lib, sweep, fmt, clippy, and build passed. `.990` is user-approved; all other gates are unchanged.) |
| U4 | Cloud lighting and surface shadows | cc:完了 [3c9266a] (QA-036 final validation complete: exact fingerprint and outside-sphere equality; candidate on/off `83.836/10.379 ms` against committed U16 `86.829/10.536 ms`, ratios `.9655/.9851`; visual criteria PASS. U14 `277.062/42.354 ms` and U15 seed-997 frozen fragmentation exact-match candidate vs detached HEAD, so they remain baseline blockers, not U4 regressions. See `docs/research/shallow-volumetric-cloud-validation.md`.) |
| U5 | Preview/export parity and channels | cc:完了 [21be76c] |
| U6 | Visual, seam, and parity validation | cc:完了 [33d55a2] |
| U11 | Performance, latency, and stress validation | cc:完了 [e0f611d] (direct EXR export; 2K stress gate PASS) |
| U7 | Remove superseded paths and document | cc:完了 [uncommitted] (verified superseded paths absent; accepted persistent-weather, bounded-volume, direct six-channel export architecture documented) |

### Deferred storm organization follow-up

| Task | 内容 | Status |
|------|------|--------|
| FE-034–047 | Clean-slate storm organization experiment | blocked/deferred; reverted to accepted checkpoint [0e2b044] |
| U15 size/anvil/organization gates | 15 (was 21 at FE-081; per-seed triage in the RV-003 section below) compliant-anvil / shear-driven-plume gate failures across the frozen seeds remain known-blocked after FE-081 de-classification | **Triage complete + user-approved gate surgery landed 2026-09-05** (`docs/research/2026-09-05-u15-triage-findings.md`): reproduction confirmed (8 plume + 6 anvil + 1 org); bisection pins the ws=1 fat-blob regression to `0e2b044` (static inland humidity source removed → one-shot coastal dump instead of transport-limited streaks; eddy diffusion aggravates, does not cause). Three Option B levers measured and rejected. User rulings: C-1 axis ≤30° → plume2-only + ws=1 downwind-organization check (centroid ≥ +8 texels downwind, upwind mass ≤ 5% — measured +33…+36 texels / 0%); C-2 L2/L1 [1.50,2.50] → [1.10,2.75]; C-3 S2/S1 lower bound 0.75 → 0.70 (user override). **Total failures 15 → 8** = 6 anvil + 1 org count (2/8) + 1 disclosed marginal (seed 19 plume2 axis 34.8°, flagged in the proposal, parked per never-force-green). **P3 follow-up (2026-09-05): the FE-034–047 "upwind anvil centroid" was a metric bug** — `u15_compliant_anvil_metrics` aggregated all sphere-wide deep cores into one phantom centroid and measured downwind/PCA there; per-core measurement shows every core drifting **+10…+17 texels downwind** (20–35× the +0.5 requirement). User ruled **C-4: adopt the per-core metric** (identical thresholds; capture = 3× core radius, nearest-core assignment; findings §6) — anvil failures now 5 (19/101/211/509/997, all single-core PCA-angle outliers 21.6–49.5° on genuinely elongated anvils), org **3/8** (7/37/73 pass; 509/997 honestly regress from phantom-pass), total **8 → 7**. Tilt investigation complete (findings §6a) resolved into **C-5 (user-ruled 2026-09-05)**: the C-4 gate sampled wind *at the centroid*, folding in each core's own ×8 convergence inflow (storm-relative), which rotates "downwind" toward the centroid-offset direction — measured deflection equals the gate angle on all 27 cores. Re-measuring against the **environmental steering flow** (base flow + neighbor convergence, own-core excluded; meteorological convention) drops worst per-core tilt 49.5°→**5.8°**, min drift **+15.3 texels**; anvil failures 5→**0**, org **8/8**, total **7 → 1**. Thresholds unchanged, no shader change, A-gates bit-identical, 288 tests green (findings §6b). Remaining known-blocked: seed-19 plume2 axis 34.8° (unrelated shear-plume gate, parked per C-1). |

The experiment corrected its selection and harness, but the bounded organizer with conservative coupling did not form qualifying U15 deep cores. Safe parameter sweeps found no viable parameter-only path. The user chose to park the work and revert; retain the terrain-driven and marine/sea-cloud gains already present at `0e2b044`. Next priority: diagnose the polar-cap cloud behavior before reopening storm organization.

FE-081 (uncommitted on top of `3011d61`) removed marine_climate conversion inflation in the spin-up; the two affected U14 source-flow gates (windward_p90, land_p90) were rebaselined from the multi-seed distribution (median − 2σ over the 8 frozen seeds) rather than single-seed floors. The U15 size/anvil/organization failures listed above are pre-existing known-blockers, unrelated to FE-081.

### DS-046 weather structure (FE-083, uncommitted on top of `8837b21`)

| Task | 内容 | Status |
|------|------|--------|
| FE-083 #1 | Bounded local eddy stabilization κ∇²(state), κ=8×10⁶ m²/s (√(κ·25600s)≈450 km), explicit blend capped at 0.24 (bounded local extrema). The cubemap stencil is not area-weighted or proven conservative across seams. | cc:完了 [uncommitted] |
| FE-083 #2 | Mesoscale perturbation: Mode 2 pressure octaves pos×8/×24 ±2.5 hPa (streams 22/23) + Mode 3 wind steering octaves (streams 20/21) for trajectory curvature and interior reach | cc:完了 [uncommitted] |
| FE-083 #3 | Scaling asymmetry fixed by raising forcing exponent 0.3→0.85 (transport stays linear; wind_scale=1 unchanged baseline). Decision rationale: linear transport vs ^0.3 forcing caused max-wind interior drain and low-wind coastal mask; 0.85 closes most of the gap while keeping headroom against the raised convergence gain | cc:完了 [uncommitted] |
| FE-083 #4 | Convergence weight in lcl_lift raised 0.70→0.95 once mesoscale signal existed | cc:完了 [uncommitted] |
| FE-083 #5 | Interior thermal convection deployed after A1 still failed: hot-lowland uplift into lcl_lift (band relative to base_temp_c), strictly gated by inland_provenance; repartitions existing vapor only | cc:完了 [uncommitted] |
| DS-046 A1 | Re-specified per DS-046 ruling (2026-08-24): **A1a** coastline decoupling — coastline-correlation of largest connected cloud-free region < T_coast=0.068 at ws {0.25,2} (detector promoted from advisory; T_coast = 50% × FE-081-era baseline at 882b7cb: −0.068/+0.135) → PASSES ws=0.25 (−0.043), FAILS ws=2 (0.083 ≥ 0.068); **A1b** land cloud ≥25% at every tested ws → PASSES ws=1/2 (30.3/37.9%), FAILS ws=0.25 (17.0%); **A1c** raw cloud-free ≤35% sphere at ws=max backstop → PASSES (33.9%); legacy habitable-band raw-area metric kept as telemetry (42.3/32.7/24.0%) | partial; do not mark green |
| DS-046 A2 | High-pass (<~1500 km) condensate RMS ≥15% of total with multi-octave energy — PASSES: 93.3% high-pass share, 90.3% sub-octave share | cc:完了 [uncommitted] |
| DS-046 A3 | Along/cross autocorrelation ratio ≤3:1 at ws=2 — PASSES: ratio 1.22 (n=10800) | cc:完了 [uncommitted] |

Validation (`target/release/sweep --weather-validation --size 512 --output-dir target/val-032`): total gate failures **23 → 19** vs the pristine-tree baseline re-measured on the same machine (baseline log `/tmp/opencode/val-baseline.log`). All five `U15 seed {X} size` gates now pass; organization improved 1/8→2/8 (still failing); generation p95 35.7 ms ≤ 36 ms with diffusion cost included; seed-211 L2/L1 = 2.042 (in required 1.5–2.5); anvil/shear plume fixtures unchanged (they encode pre-FE-083 transport semantics — reported, not weakened). A1 residual analysis: deep interiors cannot receive vapor under frozen constraints (evaporation gated by water.local×fetch, NO_SOURCE exact zero, provenance-gated phase change, locked 20×1280 s horizon), and Hadley subtropical dry belts are modeled physics, not the continent-mask defect; the ≤10% largest-free threshold needs re-specification (e.g. exclude subsidence bands) before it can go green. Three legacy mass-fingerprint pins rebaselined per the documented protocol (clean build run twice, identical hashes). Known unrelated flakes: parallel `--bin sweep` test GPU-init SIGSEGV and the export midflight-cancellation race both reproduce on the pristine tree under load.

Re-validation after the DS-046 A1 re-specification (`target/release/sweep --weather-validation --size 512 --output-dir target/val-033`, log `target/val-033-run.log`): total gate failures **19 → 17**; generation p95 34.8 ms ≤ 36 ms. New A1 block contributes exactly 2 failures: A1a ws=2 coastline-correlation 0.083 vs T_coast 0.068 (baseline coupling 0.135 reduced 38%, short of the 50% bar) and A1b ws=0.25 land cloud 17.0%. A1c backstop and A2/A3 pass.

### FE-084 bounded land evapotranspiration (uncommitted on top of FE-083)

Doctrine change (user-directed, supersedes DS-046 strict marine-only SOURCING only; the ban on fake land cloud stamping stands): land may now mint real vapor through bounded evapotranspiration — soil-moisture + vegetation recycling, physically standard.

| Task | 内容 | Status |
|------|------|--------|
| FE-084 #1 | ET source term in q_target: LAND_ET_STRENGTH=0.27 (~40% of 0.68 peak ocean supply), scaled by coverage×moisture×smooth_step(6,22 °C) surface temperature; gated water.local==0 exactly. The source-owned, ocean-dominant tracer mints land share at ×0.3 (not marine-origin evidence once ET is active); RH-target blend extends toward marine regime on transpiring land; climate-referenced maturity gates (humidity_gate / inland_provenance / warm_surface_lift) | cc:完了 [uncommitted] |
| FE-084 #2 | A1a variants (land-gated, coastal-band, eddy-κ) were implemented and measured; global variants break A1c (marine deck cohesion collapses → largest raw clear region 33.9→58%), local variants are inert on the corr metric (dominated by open-ocean boundary geometry) → reverted to DS-046 baseline steering. wind_scale changes weather spin-up transport/forcing, not wind_field reconstruction. | reverted; see A1 note |
| FE-084 #3 | Exact-zero invariants verified: NO_SOURCE bit-zero (incl. new U14 cold-inland control via 6 °C ET floor), coverage/moisture=0 exact zero, dry/stable controls hold; three doctrine pins re-specified (land recharge bounded, land provenance >0 at reduced share, storm deep-mass bounded by local ET budget); all-ocean fingerprint pins untouched (ET inert on ocean cells) | cc:完了 [uncommitted] |
| FE-088 | User-approved 24×1280 s horizon experiment was run twice at `target/val-040/run-{1,2}` and reverted: ws=2 lower-hemisphere occupancy fell 0.28979→0.28289 and condensate mean 0.04215→0.04169 versus `val-035`; A1a/A1b still fail while A1c/A2/A3 pass; 18 total failures. Next minimal untested schedule increment: 22×1280 s (28,160 s). | reverted; do not rebaseline the 36 ms gate without a measured p95 breach |

Validation (`target/val-034`, log `target/val-034-run.log`): total gate failures **17 = 17** (≤17 requirement met). A1b improved 17.0→17.8% (still <25%); A1a unchanged 0.083 (still ≥0.068); A1c 33.9% ✓; A2 93.3%/90.3% ✓; A3 1.22 ✓; generation p95 32.9 ms ≤ 36 ms ✓; seed-211 L2/L1 = 2.15 ✓; U14 exact-zero restored after ET thermal floor. Structural finding: A1b ≥25% is unreachable under the ≤25%-strength cap because occupancy threshold 0.05 needs ~0.04 condensate while the ET ceiling at harness coverage=0.5 sustains ≤~0.02 within the pinned 20×1280 s schedule; and at ws=2 the A1a boundary-decoupling and A1c deck-cohesion gates trade off through total cloud cover — every mechanism that passes one fails the other. Resolution requires a user decision: raise the A1b occupancy threshold or extend the spinup schedule, and re-pair T_coast with true-ws-dynamics A1c margins.

`target/val-034` is the canonical latest performance evidence for this uncommitted series. The land source-owned scalar includes an unowned bootstrap, so its final ΣP/ΣT is not an observable exact 0.3 ratio; the focused tracer regression instead enforces the 0.3 mixing cap (with f16 headroom) and exact zero source ownership when coverage, moisture, or the temperature gate disables land ET.

### FE-086 review corrections (uncommitted)

| Task | 内容 | Status |
|------|------|--------|
| FE-086 | Corrected ET strength/provenance documentation, renamed U15 scalar semantics to source-owned/ocean-dominant, removed unsupported eddy-conservation and wind-field rebuild claims, and added source-cap/zero-gate tracer coverage. | cc:完了 [uncommitted] |

### RV-002 review fixes (uncommitted, post-FE-088)

Delegated read-only review (RV-001, rust-reviewer contract) of the uncommitted cloud rework; this section implements the agreed fix sequence. Per the user decision recorded at val-034: test the land ET ceiling rather than extend the spinup schedule (FE-088 already falsified that lever), and re-specify the A1a detector instead of loosening T_COAST.

| Task | 内容 | Status |
|------|------|--------|
| RV-002 #1 | P0: ft_backtrace now scales by clamp(wind_scale, 0.0, 2.0) like every other reservoir (weather_spinup.wgsl) — the FT/BL partition no longer depends on wind_scale in an undocumented way. Bit-exact at ws=1 (fingerprint values unchanged with/without this edit). | cc:完了 [uncommitted] |
| RV-002 #2 | A1a detector re-specification: Ds046Grid.subsidence mask (tilt-corrected \|lat\| 20..=35°, same latitude as the warm mask); ds046_largest_free_region gained exclude_subsidence — A1a excludes Hadley subsidence belts from free-region growth (modeled physics, not a coastline-tracing defect); A1c keeps zero exclusions. Measured against unchanged T_COAST=0.068: ws=0.25 −0.039→0.038 ✓; ws=2 0.084→0.040 ✓. No recalibration needed. | cc:完了 [uncommitted] |
| RV-002 #3 | A1b ET-ceiling experiment (validation runs 3–5): LAND_ET_STRENGTH raised to 0.35/0.45/0.68 — every A-metric and the all-land doctrine value byte-identical at each value; the strength constant is not the binding limit for A1b (land q_target stays far below q_sat: sub-saturated ET vapor cannot condense without convergence). Reverted to 0.27. Resolved by RV-002 #6 (gate re-specification, measured green). | cc:完了 [uncommitted] |
| RV-002 #4 | Pin maintenance: three mass-fingerprint pins were stale against the uncommitted FE-084/FE-086 tree BEFORE this work (proven pre-existing by a revert experiment — identical hashes with/without the RV-002 edits): all-ocean 1378261711573443365→7702921282530312997, provenance legacy 16396317793306051365→4130945357148873509, provenance off 17385149919850611493→2621374564975805221 (weather.rs). Values verified identical across repeated deterministic release builds. | cc:完了 [uncommitted] |
| RV-002 #5 | Flagged, not re-pinned: preview::tests::cloud_land_segment_profile_preserves_ocean_and_repairs_tall_low_shells. Attribution complete: fails identically on pristine 8837b21 (worktree run) — predates the uncommitted rework; no file in the committed rework touches its code path. Measured ratio 1.0417 vs [0.98,1.02] (compact=0.02659, tall=0.02770). Behavior origin: d8c7de5 "Fix low-cloud sampling over land" (segment-mean low-cloud integration in the preview-only land-segment path); 882b7cb "Remove static masks from clouds" added the NOTE documenting the resulting preview/export divergence as "Left as-is for leader/designer decision". A/B experiment (land-segment blend disabled, throwaway worktree at e6f38e7): the test STILL fails with the land-segment path neutralized — the tall/compact drift is in shared sampling (weather_cloud_sample), NOT the preview-only land feature. Render visibility of the documented preview/export divergence: density maps differ by PSNR 27–31 dB / SSIM 0.89–0.94 across the 8 validation seeds (target/wt-ab-run vs target/val-rv003-run8) — clearly visible, not sub-perceptual; export lags the preview fix from d8c7de5. User decision (2026-09-03): (a) re-spec executed — band re-specified to [0.95, 1.06] around the measured 1.0417 with documented ruling in preview.rs (test passes); (b) port approved as FE-089 below. | cc:完了 [dc278ee] |
| RV-002 #6 | A1b gate re-specification (user-approved option 1): first tried a fetch restriction (warm land within N texels of a coastline) — run-6 profile showed the occupied fraction FLAT with coastal distance at ws=0.25 (≤2: 20.7% → all: 17.5%): low-wind land cloud is local physics (stratiform decks + orographic condensation), not fetch-delivered, so no radius can reach 25%. Final re-spec: full 0.25 target at ws ≥ 1.0; floor DS046_A1B_T_LOW_WIND=0.15 at ws=0.25 (catches structural collapse of land cloud without assuming the pinned horizon delivers marine vapor at low wind). Measured green: 17.5% / 30.8% / 37.0% vs 15% / 25% / 25%. | cc:完了 [uncommitted] |

Validation (target/val-rv002-run7, log target/val-rv002-run7.log): total gate failures **17** = 14 U15 anvil/shear fixtures (pre-existing, reported-not-weakened) + organization 2/8 (pre-existing) + 2 performance gates; logic-gate failures are therefore **15 ≤ 17**. ALL DS-046 A gates green: A1a both ws ✓, A1b all ws ✓ (re-specified, #6), A1c 33.9% ✓, A2/A3 unchanged ✓; lib suite 178 passed / 1 failed (only the flagged preview test, #5) / 3 ignored, ×2 identical per protocol; bin ET-share test green. Note: GPU generation p95 (492–517 ms vs the 36 ms gate) and U3 render p95 (~5.5 s) failed in every RV-002 run — sustained external load on this box (load average ~18; val-034 measured 32.9 ms here); re-run in a quiet window for performance evidence.

### RV-003 wind_scale cap raised to 4.0 (uncommitted)

User request: allow wind beyond 2.0 so clouds can be carried farther inland ("clouds still end up mid-continent"). The [0,2] cap was enforced in three places — the shader transport displacement (transport_substeps, weather_spinup.wgsl), the ft_backtrace displacement (RV-002 P0 line), and the Rust CFL mirror (outgoing_cfl_with_interval, weather.rs) — plus the UI slider. All four raised to 4.0 in lockstep. The substep scheduler derives its count from the same clamped displacement, so the per-substep step stays within MAX_SUBSTEP_TEXELS at any wind (no stability change; ws=4 simply doubles the substeps of ws=2). No test scene uses wind_scale > 2.0, so every pin and gate is bit-exact — verified: lib suite 178 passed / 1 failed (only the flagged preview test), identical to before the change.

| Task | 内容 | Status |
|------|------|--------|
| RV-003 #1 | Transport + ft_backtrace displacement cap raised 2.0 → 4.0 (weather_spinup.wgsl), Rust CFL mirror (weather.rs) and UI slider (app.rs) in lockstep; bit-exact for wind_scale ≤ 2.0. | cc:完了 [uncommitted] |
| RV-003 #2 | ws=4.0 added to the DS-046 A-metrics sweep as a telemetry-only point (no gates above 2.0), with equirect cloud-map dumps at ws=2 and ws=4 (ds046_cloud_map_ws{2,4}.ppm + PNG). Measured: land_cloud(warm) 37.0% → **51.9%** (+14.9 pt — vapor now crosses full continents), coast_corr 0.040 → 0.017 (coastline-tracing defect essentially gone at extreme wind), largest_free(habitable) 5.4% → 6.2%. Gate set unchanged: total failures 17 = pre-existing + perf load artifacts. | cc:完了 [uncommitted] |
| RV-003 #3 | ws=4 gate re-spec (user-approved): DS-046 validated range extended [0.25, 2.0] → [0.25, 4.0] — A1a now gated at {0.25, 4.0}, A1b target applied at all four points, A1c backstop moved ws=2 → ws=4. First measurement (target/val-ws4-gate-run.log): A1c raw free region **34.1% ≤ 35%** ✓ (thin margin — 0.9 pt), A1b@4 51.9% ≥ 25% ✓, A1a@4 coast_corr 0.017 < 0.068 ✓; total failures still 15 = parked U15 only, zero new. No threshold changed — pure range extension locking in the RV-003 #2 telemetry values as gates. | cc:完了 [2da39f4] |

Validation (target/val-rv003-run8, log target/val-rv003-run8.log): all gates at ws ≤ 2 identical to run 7; ws=4 telemetry as above. Cloud maps: target/val-rv003-run8/ws2.png / ws4.png (equirect, land warm-tinted, ocean blue; condensate low+deep normalized). Note: the forcing term (wind_scale^0.85) and lift terms already responded super-linearly above 2 before this change — only transport was frozen at 2; RV-003 makes transport consistent with them. RV-003 #3 validation (target/val-ws4-gate-run.log): extended gate range [0.25, 4.0] green on first measurement — A1c@4 34.1% ≤ 35%, A1b@4 51.9% ≥ 25%, A1a@4 0.017 < 0.068; parked U15 failures unchanged (15).

U15 triage (measured, run 8): the 15 failures decompose into three distinct modes across 8 frozen seeds plus the organization gate. (a) Elongation collapse L2/L1 < 1.5 — ws=2 plumes barely longer than ws=1: seeds 19 (1.09), 37 (1.09), 73 (1.33), 101 (1.03). (b) Sharpness collapse S2/S1 < 0.75 — ws=2 plumes blunter than expected: seeds 7 (0.59), 37 (0.67), 73 (0.74, marginal), 211 (0.68), 997 (0.63). (c) Axis misalignment — seed 509 scale-1 plume axis 59.8° from the wind (>30° gate). Organization: 2/8 seeds qualify (known since the FE-034–047 experiment was parked with "no viable parameter-only path"). Physical reading: the land-ET/RH-blend rework — the same change that fixed A1b — adds distributed moisture along transport paths, and sub-linear forcing (ws^0.85) reduces the relative ws=2 boost; together they weaken the wind-speed dependence of anvil morphology, so stronger wind no longer stretches/sharpens plumes proportionally. Status: kept known-blocked pending user decision — recalibrating the ratio bands would gut the gates' meaning (they encode "stronger wind = longer, sharper anvils"), while fixing the physics risks regressing A1b/A1c, which depend on the same inland-moisture mechanism.

### FE-089 export land-segment parity (uncommitted)

User-approved follow-up to RV-002 #5: close the documented preview/export divergence by porting d8c7de5's segment-mean low-cloud integration into cloud_export.wgsl. Requirements: docs/brainstorms/2026-09-03-export-land-segment-parity-requirements.md; plan: docs/plans/2026-09-03-001-feat-export-land-segment-parity-plan.md.

| Task | 内容 | Status |
|------|------|--------|
| FE-089 #1 | cloud_export.wgsl main() radial march now calls the shared weather_cloud_layers_land_segment with radial band-edge segments (segment_start/end = direction × (1 + h/radius_km)); ocean texels bit-exact via the land gate early return; U5 test updated to assert export uses the shared land-segment path (the old weather_cloud_sample assertion pointed at the entry point that no longer appears in the file). | cc:完了 [dc278ee] |
| FE-089 #2 | Validation: full lib suite green — 179 passed / 0 failed / 3 ignored (target/val-fe089-lib2.log), zero pin churn so no re-baselining needed; sweep at exactly 17 failures = 15 parked U15 + 2 environmental perf gates, no new failures (target/val-fe089-run.log). | cc:完了 [dc278ee] |

### Perf-gate ignore switch (c50c7b8)

User-approved: allow ignoring the environmental performance gates to continue work. `PLANET_GEN_IGNORE_PERF_GATES=1` downgrades the three queue p95 checks (generation, render, U3 render fixture) from fatal to reported-only; correctness gates — including parked U15 — are never ignored, and perf stays fatal by default. Verified: target/val-perf-ignore-run.log — 2 perf failures listed as ignored, 15 U15 failures remain fatal (exit 101). Note the environmental load has worsened since val-034 (generation min 664 ms vs 410 ms; U3 p95 10.4 s). User ruling (2026-09-04): **performance parked / side-tracked** — the quiet-window perf re-run is deferred indefinitely; `PLANET_GEN_IGNORE_PERF_GATES=1` is the standing convention for validation runs on this box until the user reopens it. Perf gate thresholds and code are unchanged; a green perf claim still requires a run without the env var in a quiet window.

### FE-090 vegetation → weather feedback (S1 implemented)

User-approved scope: S1 inline per-texel vegetation proxy (the requirements doc's recommended first step). Land ET has no vegetation state today — et_capacity is global-coverage × global-moisture × temperature window, so a Saharan and an Amazonian cell at the same temperature contribute identical ET. Requirements: docs/brainstorms/2026-09-04-vegetation-weather-feedback-requirements.md; plan: docs/plans/2026-09-04-001-feat-vegetation-weather-feedback-plan.md (FE-090, completed).

| Task | 内容 | Status |
|------|------|--------|
| FE-090 #1 | S1 vegetation proxy + et_capacity multiply in weather_spinup.wgsl: veg_moisture = (1 − rain_shadow·0.6) × mix(0.10, 1.0, marine), treeline cap smooth_step(2.2, 3.4 km), ice zero; calm-wet mask inherits via et_capacity | cc:完了 [7a7ea42] |
| FE-090 #2 | Pins: ZERO churn — all three fingerprint fixtures are all-ocean where et_capacity is exactly 0 (water.local gate); bit-exact by construction, verified green ×2. Ruling documented in the plan's Findings. | cc:完了 [7a7ea42] |
| FE-090 #3 | Lib suite green ×2: 179 passed / 0 failed / 3 ignored (target/val-fe090-lib.log, val-fe090-lib3.log). One run-2 failure was an unrelated pure-CPU export-staging race under concurrent load (rows_completed 1025 vs 1024); passed in isolation and on the clean rerun. | cc:完了 [7a7ea42] |
| FE-090 #4 | DS-046 re-measured (target/val-fe090-run): A metrics IDENTICAL to baseline at reported precision — A1a 0.038/0.056/0.040 vs T_COAST 0.068, A1b 17.5/30.8/37.0% ≥ targets, A1c 33.9% ≤ 35%, A2/A3 unchanged → no threshold re-specification needed | cc:完了 [7a7ea42] |
| FE-090 #5 | U15 per-seed deltas (parked, NOT re-baselined): plume response_p95 scale1 +7.5…+13.4%, scale2 +25.8…+31.4% across all 8 seeds; failing set unchanged (same 15). Pathway: et_capacity feeds calm_wet_land_mask (FE-084) — sparse vegetation weakens the stratiform regime and strengthens the convective catalyst; direction physically consistent (dry surfaces → more deep convection) | cc:完了 [7a7ea42] |
| FE-090 #6 | A/B vs baseline target/val-perf-ignore-run: all 16 U14 fixture density images bit-identical; DS-046 equirect cloud maps sub-pixel drift only (ws2: 45/32768 px, max Δ2/255; ws4: 53/32768 px, max Δ1/255) — below perceptual threshold | cc:完了 [7a7ea42] |
| FE-090 #7 | Plans.md + plan doc stamped (status: completed) | cc:完了 |

Validation (target/val-fe090-run.log, PLANET_GEN_IGNORE_PERF_GATES=1): total gate failures 15 = the same parked U15 set (zero new, zero resolved) + 2 perf gates reported-ignored. Interpretation (plan Findings): in the DS-046 scene ET source magnitude is not the binding limit for land-cloud formation (RV-002 #3: 2.5× LAND_ET_STRENGTH left every A-metric byte-identical — land q_target ≪ q_sat, condensation needs convergence regardless), so S1's scene-scale cloud signature is sub-perceptual there; its measured effect is convective-response modulation (U15 deltas above). User ruling (2026-09-04): **accepted as-is** — the proxy is physically correct plumbing and the sub-perceptual scene-scale signature is documented behavior, not a defect; amplification or deferral remains available if a later phase-change change makes ET rate-limiting.

---

## Archived: Terrain Diffusion and Imported Terrain

Terrain Diffusion is dropped as a whole-planet product path: the procedural control remains `NO-GO`, native export is `NO-GO`, and TorchScript replay is `NO-GO`. The committed evaluator, spike plans, and research manifests are retained as negative evidence; no Terrain Diffusion or imported-terrain implementation is active. See [the procedural-terrain plan](docs/plans/2026-07-28-003-feat-procedural-terrain-realism-plan.md), [evaluation manifest](docs/research/terrain-diffusion-evaluation-manifest.md), [native manifest](docs/research/terrain-diffusion-native-spike-manifest.md), and [LibTorch manifest](docs/research/terrain-diffusion-libtorch-spike-manifest.md).

Archived evaluation plan: [docs/plans/2026-07-12-001-feat-terrain-diffusion-evaluation-plan.md](docs/plans/2026-07-12-001-feat-terrain-diffusion-evaluation-plan.md)

| Unit | 内容 | Status |
|------|------|--------|
| U1-U4 | Evaluation-only artifact harness | Archived / not planned; local evidence remains `NO-GO` / `NOT_RUN` as recorded. |

### Archived imported-terrain path

The former import path is also retired. Its infrastructure is retained only as historic evidence; approved candidate is NOT AVAILABLE and product activation/readiness are NOT RUN. Approval rejects `KNOWN_NO_GO_CONTROL_FNV=243e1887675e77a8` and `KNOWN_NO_GO_VALIDATOR_COMMIT=0cba9579e68f0fc72a75d21db2d655496ef76d09`.

Plan: [docs/plans/2026-07-26-001-feat-approved-terrain-artifact-import-plan.md](docs/plans/2026-07-26-001-feat-approved-terrain-artifact-import-plan.md)

| Unit | 内容 | Status |
|------|------|--------|
| U1-U4 | Retained import infrastructure | Archived [a1fcf3f7e60a097a83d241fd7b9a9c46e99aa7ac]; no product activation. |
| U5 | Real candidate activation evidence | Archived / NOT RUN; no activation is planned. |

---

## Phase 5.24: Save/Load Planet Files

Plan: [docs/plans/2026-09-21-001-feat-save-load-planets-plan.md](docs/plans/2026-09-21-001-feat-save-load-planets-plan.md)

| Unit | 内容 | Status |
|------|------|--------|
| U1 | planet_file module: PlanetFile format (47 fields), checked_load validation, default_filename, tests + serde/serde_json/rfd deps | cc:完了 [cfc5b5e] |
| U2 | App wiring: collect/apply settings, rfd save/load dialogs, top-bar SAVE/LOAD buttons + transient feedback, S/L shortcuts | cc:完了 [cfc5b5e] |
| U3 | Viewport state in file (v2): view_mode, rot, zoom, pan saved/restored as the user left the viewport | cc:完了 [d72e838] |

---

## Phase 7: Blender Importer Addon

Pure-Python Blender addon that imports generated textures and sets up materials.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 7.1 | Addon skeleton: Blender addon with `bl_info`, register/unregister, sidebar panel in 3D Viewport | Addon installs in Blender 4.x, panel appears in N-panel | - | cc:完了 [53eaff9] |
| 7.2 | "Import Planet" operator: file browser to select planet output directory, load all texture files as Image datablocks | Test: all texture files load into Blender's Image Editor | 7.1 | cc:完了 [53eaff9] |
| 7.3 | Material builder: create Principled BSDF node tree, wire albedo→Base Color, normal→Normal Map→Normal, roughness→Roughness, height→Displacement | Test: material node tree is correctly wired; render shows textured planet | 7.2 | cc:完了 [53eaff9] |
| 7.4 | "Create Planet" mode: generate a UV sphere/icosphere with cube-projection UVs, apply material | Test: one-click produces a textured sphere in the scene | 7.3 | cc:完了 [53eaff9] |
| 7.5 | "Apply to Selected" mode: apply material to user's selected mesh object | Test: selecting an existing sphere and clicking "Apply" textures it correctly | 7.3 | cc:完了 [53eaff9] |
| 7.6 | Cycles + EEVEE compatibility: material works in both render engines (Displacement node setup differs) | Test: render in both Cycles and EEVEE produces correct results | 7.3 | cc:完了 [53eaff9] |

---

## Phase 8: Advanced Visual Features

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 8.1 | Lava glow along plate boundaries: volcanic emission at tectonic faults, tectonic activity slider | Orange-red glow at convergent/divergent boundaries, configurable intensity | Phase 4.8 | cc:完了 [eff66f0] |
| 8.2 | Lens flare near planet limb: procedural flare when sun is near the edge | Cinematic lens flare effect, subtle and adjustable | Phase 5.7 | cc:完了 [eff66f0] |
| 8.3 | Ocean specular / sun glint: bright reflection on water surface toward sun | Visible sun glint on oceans, PBR-correct | Phase 4 | cc:完了 [eff66f0] |
| 8.4 | Ring system: Saturn-like rings with color gradients, transparency, shadow casting on planet | Configurable ring tilt, inner/outer radius, color gradient, planet shadow on rings | Phase 5 | cc:完了 [eff66f0] |
| 8.5 | Ring export: single pixel width gradient texture (at least 4K) for Blender use | Exported 4K+ gradient PNG with transparency for ring shader | 8.4, Phase 7 | cc:完了 [eff66f0] |
| 8.6 | Broad hill-scale AO: `ao.png` from a smooth, band-passed CPU field (`terrain_ao.rs`) instead of per-pixel curvature; optional "Bake AO into albedo" export toggle with strength | `terrain_ao` tests green; ao.png has no pixel speckle and no cube-face seams | 8.5 | cc:完了 [ffe77ac] |

---

## Phase 9: Advanced Tectonics

Three-tier tectonic simulation with UI toggle between modes.

### Phase 9a: Better Boundary Physics

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 9a.1 | Research: survey tectonic plate simulation techniques | Research doc in docs/research/ | - | cc:完了 (covered by [docs/research/tectonic-algorithms.md](docs/research/tectonic-algorithms.md) §1–2, §4, §11) |

(FE-054: local Euler plate velocities, boundary classification, subduction/rift terrain, and perf benchmark verified; cc:完了)

### Phase 9b: Plate Motion Simulation (continental drift)

Plan: [docs/plans/2026-10-17-001-feat-plate-motion-history-plan.md](docs/plans/2026-10-17-001-feat-plate-motion-history-plan.md). The Plates view now mirrors `plates.wgsl` (the 9b.2 overlay had copied the unused multi-pass shader's warp and bias) and draws history features.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 9b.1 | Research: plate motion algorithms (Euler poles, velocity fields, collision detection) | Research doc | Phase 9a | cc:完了 (covered by [docs/research/tectonic-algorithms.md](docs/research/tectonic-algorithms.md) §3 Euler poles, §4.5 PlaTec collision, §11 implementations) |
| 9b.2 | Plate velocity field: motion vectors per plate, relative velocities at boundaries | Velocity vectors in Plates debug view | 9b.1 | cc:完了 [f4bfcd4] (Plates view re-derives the terrain's plate assignment from an uploaded plate buffer: plate tint, boundaries colored by the terrain's own classify_boundary — convergent red / transform yellow / divergent cyan — and Euler velocity arrows on a cube-face grid) |
| 9b.3 | Time-stepping: N geological timesteps, accumulate collision/rift history | Geological age slider | 9b.2 | cc:完了 [e06215f] (`tectonic_history.rs`: lattice seeds per plate rotate about Euler poles in 5 Myr steps, poles reorganise ~every 150 Myr, oceanic seeds subduct and spreading refills gaps; GEOLOGIC TIME slider 0–3000 Myr, saved in planet files, used by export; 0 Myr bit-identical) |
| 9b.4 | Collision history → terrain | Older planets = more complex terrain | 9b.3 | cc:完了 [e06215f] (history rides as trailing records in the plate buffer; `plates.wgsl` uses multi-seed plate distance, nearest-seed boundary normals and adds suture, arc and rift belts whose relief erodes with age) |
| 9b.5 | Continental assembly/breakup | Supercontinents form and break with age | 9b.4 | cc:完了 [e06215f] (continental collisions merge plates; merged continents rift into diverging halves after 200–350 Myr; tests check a merge-then-split cycle and continental area within ±0.10) |

### Phase 9c: Mantle Convection

Plan: [docs/plans/2026-12-25-001-feat-mantle-convection-plan.md](docs/plans/2026-12-25-001-feat-mantle-convection-plan.md).

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 9c.1 | Research: simplified mantle convection (Rayleigh-Bénard on sphere) | Feasibility doc | Phase 9b | cc:完了 |
| 9c.2 | Convection cell simulation | Pattern visible in debug view | 9c.1 | cc:完了 |
| 9c.3 | Derive plate boundaries from convection | Plates emerge from convection | 9c.2 | cc:完了 |
| 9c.4 | Full pipeline integration | End-to-end convection-driven generation | 9c.3 | cc:完了 |

---

## Phase 10: Polish & Distribution

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 10.1 | Error handling: GPU OOM/device lost → UI error message | App doesn't crash on GPU errors | Phase 5 | cc:完了 [155a63f] |
| 10.2 | Cross-platform CI: GitHub Actions for Linux, macOS, Windows | CI green on all 3 | Phase 5 | cc:完了 [155a63f] |
| 10.3 | README: install, usage guide, parameter reference, example renders | Full documentation | 10.2 | cc:完了 [155a63f] |
| 10.4 | Blender addon packaging: zip + install instructions | Install via Preferences | Phase 7 | cc:完了 [155a63f] |
| 10.5 | Save flow and 0.2.0: version-aware incremental save (`abc.001` → `abc.002`, `_` `-` `.` separators, optional `v`, past the highest sibling), SAVE / SAVE AS… / SAVE +1 buttons, current file and unsaved marker in top bar and title, atomic writes, CHANGELOG | `planet_file` incremental-name tests, `atomic_write_replaces_file_and_leaves_no_temp` | 10.1 | cc:完了 [b5ec028] |

---

## Recorded Amendments

- 2026-07-19: U14's historical `-10°C` cool-marine dominance fixture is superseded because it represents pack ice under the Earth model. The `+5°C` matched ocean/inland fixture tests open-water stratocumulus; the geographic polar/pack-ice gate and production persistent-ice settings (`-15..-6°C`, supply suppression `.25`, phase penalty `.15`) remain unchanged.
- 2026-09-23: A hand-rolled multithreaded OpenEXR ZIP writer (two-phase: let Imf write the header, then append self-assembled deflate blocks) was reverted to the committed single-threaded `Imf::writePixels(1)` writer. It grew unbounded memory in a flush loop and emitted malformed files (`Invalid("block index")`). The 240s 8K gate (12.3) is met by staged mmap I/O, not by parallelizing EXR compression; revisit only with a bounded-memory block design that keeps Imf's on-disk format authoritative.

---

## Phase 11: UI Redesign — Instrument Panel Shell

Full UI review + redesign of the egui shell: functionalist instrument-panel lineage, OKLCH token theme, tabbed control rail, viewport header + HUD, inspector readouts, status bar, presets, and a data-driven control grammar for extensibility. All prior controls preserved; rings and lava glow (engine-wired but previously unexposed) now have UI.

Plan: [docs/plans/2026-09-05-001-feat-ui-redesign-instrument-panel-plan.md](docs/plans/2026-09-05-001-feat-ui-redesign-instrument-panel-plan.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 11.1 | UI review + lineage/tokens/IA doc | Review findings R1–R9 documented in plan | - | cc:完了 [510908e] |
| 11.2 | `src/ui/theme.rs` — OKLCH tokens, egui style override | Zero framework-default highlights; token tests green | 11.1 | cc:完了 [510908e] |
| 11.3 | `src/ui/widgets.rs` — param rows (units, modified-dot, dbl-click reset), chips, instruments, HUD | Headless widget render test passes | 11.2 | cc:完了 [510908e] |
| 11.4 | Shell: top bar / tabs / viewport header+HUD / inspector / status bar; control-parity migration | All previous controls reachable; dirty-flag semantics unchanged | 11.3 | cc:完了 [510908e] |
| 11.5 | Expose rings + lava glow; preset table (7 archetypes) | Sliders drive existing uniform fields; presets apply bundles | 11.4 | cc:完了 [510908e] |
| 11.6 | Help overlay (F1/?), shortcut polish, double-click canvas reset | Documented in help window and status bar | 11.4 | cc:完了 [510908e] |
| 11.7 | `cargo test --lib` green + new UI tests; zero build warnings | 190 passed / 0 failed | 11.4 | cc:完了 [510908e] |

---

## Phase 12: 8K Export Stability & Staging I/O

Diagnosis of the 8K export crash: not an app leak (measured VRAM delta ~350MB). Root cause chain — Vulkan out-of-memory under a memory-constrained adapter loses the shared wgpu device, and the next main-thread device call panics, killing the app. Second issue: 8K equirect row materialization is I/O-bound (~190s/layer; each of ~412K region reads did `File::open` + 512 seek/read syscalls).

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 12.1 | Graceful GPU OOM: `on_uncaptured_error` flag + one-shot update-loop cleanup (cancel export, clear pending work, error banner) + per-site same-frame guards | App stays alive with banner after VRAM OOM; no panic on next device call | - | cc:完了 [8005917] |
| 12.2 | Export worker `catch_unwind`: wgpu panic in export thread becomes `ExportProgress::Error`, not a dead channel | Worker panic surfaces as UI error event | 12.1 | cc:完了 [8005917] |
| 12.3 | Staged face reads via per-face `mmap` (memmap2): region read = memcpy from page cache, no per-row syscalls; skip f32 zero-fill | `perf_bench --u2-8k` layer staging well under the 240s gate; staged tests green | - | cc:完了 [fb7d295] |

---

## Phase 13: Blender Cloud Bridge

Planet Gen exports low-resolution cloud, climate and wind driver maps; the Blender add-on keeps the v10 shader's procedural cloud detail and takes placement from the drivers, so close-range clouds stay sharp without a 16K export.

Plan: [docs/plans/2026-10-12-001-feat-blender-cloud-bridge-plan.md](docs/plans/2026-10-12-001-feat-blender-cloud-bridge-plan.md), billow follow-up: [docs/plans/2026-10-13-001-feat-billow-cloud-bridge-plan.md](docs/plans/2026-10-13-001-feat-billow-cloud-bridge-plan.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 13.1 | Driver map export (`cloud_drivers.wgsl`, three RGBA EXRs at weather resolution) | Streaming export test reads all three maps at expected size | - | cc:完了 [22601eb] |
| 13.2 | Blender bridge (`cloud_bridge.py`, Drive Clouds / Aligned Surface operators, CLI) | Drive Strength 0 renders identical to v10 | 13.1 | cc:完了 [22601eb] |
| 13.3 | Billow edge-erosion bridge: `cloud_density.exr` is the cloud, inverted Worley octaves + wisps erode edges only, wind-warped and zonally stretched; v10 recipe removed | Headless Risa render: same placement as the map, puffy edges, smooth cores | 13.2 | cc:完了 [6d9259e] |
| 13.4 | Unused cloud outputs opt-in: `clouds.exr` (`cloud_reconstruction`) and cloud/climate drivers (`cloud_drivers`) off by default; add-on no longer loads cloud EXRs on import | `cloud_maps_skip_reconstruction_unless_requested`; streaming tests green | - | cc:完了 [6d9259e] |

---

## Phase 14: Preview Cloud Detail

The preview drew the solver's normalized condensate as thin gray veils. Detail maps each column to a physical optical depth with two-stream shading and erodes thin columns and margins with the bridge's billows, so clouds read as bright decks and broken cumulus over clear sky. Preview only: `cloud_detail` = 0 renders the previous field exactly; export and the Blender bridge are unchanged.

Requirements: [docs/brainstorms/2026-10-17-preview-cloud-detail-requirements.md](docs/brainstorms/2026-10-17-preview-cloud-detail-requirements.md), plan: [docs/plans/2026-10-17-002-feat-preview-cloud-detail-plan.md](docs/plans/2026-10-17-002-feat-preview-cloud-detail-plan.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 14.1 | Physical optical depth (`36 * (d - 0.05) * t^0.6`, two-stream `ln(1 + 0.075 tau)`) and bridge billow erosion per column in `preview_cubemap.wgsl`; sun path uses the same column | Thin uniform veil breaks into cloud and clear sky; thick decks keep no holes and under 6% ripple | 13.3 | cc:完了 [2c8d14e] |
| 14.2 | Sub-texel lookup warp, footprint octave filtering, wind-aligned billow stretch, ice sheet gain without noise | Seeds 42/73/137 captures: no texel blocks or shimmer, storm and cirrus swirls kept | 14.1 | cc:完了 [2c8d14e] |
| 14.3 | Skylight on cloud tops; surface shadows from the detailed column | Clear sky gets no cloud light or shadow (bit-identical with detail 0 and 1) | 14.1 | cc:完了 [2c8d14e] |
| 14.4 | Clouds > Detail slider, `PlanetFile::cloud_detail`, `_pad4` slot becomes `cloud_detail`; export pins 0 | Detail 0 matches the previous preview; cloud seed does not change the detailed render | 14.1 | cc:完了 [2c8d14e] |
| 14.5 | Review pass: `t^0.6` contrast curve with 0.05 clear level (faint haze between ripples, bright cores), gain 36, skylight 0.24, soft-min Worley dome relief lighting at low sun | Seeds 42/73/137 captures: whiter decks, clear ocean between ripples, no faceting or grain on storm decks | 14.1 | cc:完了 [01aa98a] |
| 14.6 | Blender bridge uses the preview's thickness mapping: `36 (d - 0.05) * kept * t^0.6` optical depth, two-stream opacity `a tau / (1 + a tau)` instead of `1 - exp(-6 m)`, bump relief from the visible cloud; Opacity input replaced by Depth Gain, Contrast, Diffusion, Relief | Headless Blender renders of seed 42 from three sides: decks show graded cores and solver ripples instead of flat white blobs, no billow grain | 13.3, 14.5 | cc:完了 [e25e1c7] |
| 14.7 | Clouds > Advanced > Thin lift (0-1, saved as `cloud_thin_lift`): shared `sample_weather_mass` raises thin columns' condensate up to 3x (`1 + 2 lift exp(-column / 0.05)`) in preview and exported cloud density; drivers stay raw | `thin_cloud_lift_raises_thin_columns_and_leaves_thick_decks_and_clear_sky`; lift 0 is exact | 14.5 | cc:完了 [b89b206] |

---

## Phase 15: Cloud Synthesis

The exported cloud layer was the weather solver's 384-per-face condensate magnified to 2-8K: one wind-streaked texture everywhere, no weather systems, 0.17 cloud fraction and nothing below 26 km. Synthesis keeps the solver as the physical hint and rebuilds each column from synoptic systems (storm-track cyclones from the baroclinic wavelength, ridges, secondary waves, tropical cyclones), climatological regimes (ITCZ systems, trade cumulus flowers, west-coast decks, open cells, polar stratus, dry land, jet cirrus) and a two-level probability remap that keeps the cloud amount resolution independent. One shader serves preview and export; Clouds > Structure 0 is the solver field exactly.

Requirements: [docs/brainstorms/2026-10-18-cloud-synthesis-requirements.md](docs/brainstorms/2026-10-18-cloud-synthesis-requirements.md), plan: [docs/plans/2026-10-18-001-feat-cloud-synthesis-plan.md](docs/plans/2026-10-18-001-feat-cloud-synthesis-plan.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 15.1 | `cloud_synthesis.rs` weather-system catalogue: Eady-wavelength cyclones per hemisphere, stage/latitude life cycle, winter shift, secondary frontal waves, ridges, warm-open-water tropical cyclones; uniform block of 48 systems | Catalogue unit tests: 5-9 lows per hemisphere over six seeds, latitude and radius bands, faster rotation gives more and smaller lows, tropical cyclones need warm open water, deterministic | - | cc:完了 [dbaa872] |
| 15.2 | `cloud_synthesis.wgsl`: system templates (open wave wound up by stage into comma and spiral, dry slot, waving cold-front band; tropical eye, overcast and rainbands; ridge subsidence), scale-dependent wind-up and tapered swirl | 8K crops: comma head, spiral wrap, dry slot and trailing front; no cuts at system reach | 15.1 | cc:完了 [dbaa872] |
| 15.3 | Regimes from circulation belts, coast-blurred land, temperature and solver hints; three-band fBm (gain 0.64), measured-statistics Worley cells, flowers and MCS blobs (neighbour union), two-level probability remap, resolution-gated fill holes, thin cirrus layer | Seed 42 2K: global cloud fraction 0.44 (R > 0.1), storm tracks ~0.7, subtropical ocean ~0.15-0.25, zonal spectrum slope -1.80 (real NASA map -1.37 at 1K, baseline -1.79 blur); `synthesized_cloud_amount_does_not_depend_on_export_resolution` | 15.2 | cc:完了 [dbaa872] |
| 15.4 | Integration: explicit-mass column/layer samplers in `cloud_density.wgsl`; export binding 8 and `ExportConfig::cloud_synthesis`; preview binding 7, per-ray synthesized column, billow erosion fades out; Clouds > Structure slider and `PlanetFile::cloud_synthesis` (missing = 1); bridge Erosion default 0.15 | `synthesized_cloud_export_is_deterministic_tile_independent_and_seam_safe`; `cloud_synthesis_restructures_the_preview_and_strength_zero_is_exact`; existing suites at strength 0 | 15.3 | cc:完了 [dbaa872] |
| 15.5 | `cloud_capture` tool: equirect maps of the exported column, row bands for 8K crops, watch mode re-reading the shader | Seeds 42 / 137 / 7 maps and 8K crops reviewed | 15.3 | cc:完了 [9c6613b] |
| 15.6 | Look fixes after the handoff: noise advected through the systems' circulation and the storm-track jets (camo), sparse trade cumulus and thickness from the shape excess (gray veil), one-wrap cyclones, blob `ragged` following the noise (soap bubbles, ITCZ pearls), weighted fan of soft taps for the decks (coastline copies), polar lows (polar camo) | Seed 42 2K: cloud fraction 0.42, clear (R < 0.01) 0.23 -> 0.39, veil 0.37 -> 0.19, bright 0.13 -> 0.23; polar lows unit test; before/after captures per defect | 15.5 | cc:完了 [b0fb7cc] |
| 15.7 | Close-up look and planet coupling: closed cells shade decks with soft lanes instead of cutting Voronoi floes, open cells as clumpy rings around rounded clear centres, fibrous cirrus with soft margins, no pinholes in near-full decks, resolved edges thin out; rotation sets zonal banding and jet width, wind strength the jet shear and cumulus streets; `cloud_closeup` capture tool | Zoom-20 before/after at seed 42 (deck 44,157, open cells -44,-74, cirrus 37,-113); 2K cloud fraction 0.417 -> 0.404; rotation 8/24/72 h and wind 0/1/3 captures differ; `wind_strength_and_rotation_reach_the_shader` | 15.6 | cc:完了 [643708c] |
| 15.8 | Synthesized clouds set their own heights: decks under a low inversion (~1-2 km), cumulus tops rising with their cores, frontal and tropical shields at 45-80 % of the tropopause by thickness, convective clusters reaching it, resolved fine structure varying tops within a cloud; preview volume and `cloud_height.exr` use the synthesized geometry, strength 0 keeps the solver's | Seed 42 2K: median mid-cloud height 1.77 -> 2.30 km, deep-cloud tops p50 3.3 -> 7.4 km, low-only columns unchanged (~1.5 km), height vs deep share r 0.09 -> 0.47; optical depth and cover identical | 15.7 | cc:完了 [b1275b4] |
| 15.9 | Tropical cyclone look and Storms controls ([plan](docs/plans/2026-10-20-001-feat-tropical-cyclone-look-plan.md)): Storm count / size drive the synthesized cyclones, new Storms > Intensity walks the Dvorak sequence (curved band, CDO, ragged then clear eye); tropical templates override fronts instead of being averaged; eye wall falls off onto broken low cloud; noise wound into each storm before the jet flow | Seed 42 before/after at zoom 5/14/40, intensity and size sweeps; `storm_controls_set_count_size_and_intensity`, `cool_tropics_get_fewer_of_the_requested_storms` | 15.8 | cc:完了 [1d508f2] |

Results, the defects fixed after the handoff and the iteration tooling are in `docs/plans/2026-10-18-001-feat-cloud-synthesis-plan.md`.

---

## Phase 16: Rocky Worlds

MOON, MERCURY and MARS rendered as one Earth desert (plate continents, camouflage blotches, blue lakes and limb, no craters, disk albedo ~0.28 and red/blue ~1.3 for all three) with atmospheres they cannot keep. A stagnant-lid crust is now built as a stratigraphic history (crust, dichotomy, basins, volcanic resurfacing, dated cratering, degradation), the atmosphere follows escape physics and the look follows the units. Earth renders and terrain stay identical.

Requirements: [docs/brainstorms/2026-10-20-rocky-worlds-requirements.md](docs/brainstorms/2026-10-20-rocky-worlds-requirements.md), plan: [docs/plans/2026-10-20-002-feat-rocky-worlds-plan.md](docs/plans/2026-10-20-002-feat-rocky-worlds-plan.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 16.1 | `scene.rs` shared settings-to-pipeline path, `presets.rs`, `planet_capture` tool (globe, full phase, terminator, close-up, export albedo, stats) | Before captures of every preset from main | - | cc:完了 [a27ef7d] |
| 16.2 | Physics: cosmic shoreline retention (Zahnle & Catling 2017), triple-point water to polar ice, stagnant lid, crater age, erosion, maria vs shields by mass, dust, airless; `SurfaceOverrides` | Mars 0.006 bar and no liquid water, Moon and Mercury airless; `earth_is_unchanged_by_the_rocky_surface_model`, shoreline and history tests | 16.1 | cc:完了 [4e73d19] |
| 16.3 | Terrain `rocky.wgsl`: Pike morphometry with 1/g transition, Neukum chronology with saturation, per-crater age ranks buried by provinces, multi-ring basin catalogue (younger excavate older, lowlands bury), flooded basins and Procellarum plains, dichotomy, volcanic rise with shields and rift; plate relief fades with the lid | `stagnant_lid_terrain_records_impacts_tiles_match_and_earth_is_unchanged`; Mars relief -10.2 / +19.3 km (MOLA -8.2 / +21.2), Moon p01 -7.7 km | 16.2 | cc:完了 [c0bc5b2] |
| 16.4 | Look: lunar palette with maria, fresh craters and rays, Mercury LRM and bright plains, Mars dust over basalt, frost caps with spiral troughs, lunar-Lambert and opposition surge, black airless shadows, relief cast shadows with phase-aware hiding, delta-M Mars dust haze, no clouds in thin air; export albedo and roughness parity | Moon albedo 0.14, red/blue 1.24; Mars red/blue 3.29; Mercury 0.13; rocky case in `tile_local_gpu_maps_match_monolithic_output`; Earth captures identical | 16.3 | cc:完了 [8ccd281] |
| 16.5 | Controls: TERRAIN > surface history (Plate activity, Crater age, Maria, Volcanoes with AUTO, Dichotomy), CLIMATE > Pressure (log) and Dust, inspector pressure and crater age, GEOLOGY view, planet-file fields, MARS preset dichotomy | `surface_overrides_roundtrip`; before/after images in project files `rocky-worlds/` | 16.2 | cc:完了 [c0bc5b2] |
| 16.6 | Review fixes: export albedo keeps Earth's mountain snow, terrain/export sea-level rounding kept (`scene::terrain_sea_level`), Mars frost in export roughness; horizon march curvature +d²/2 and solar-disk penumbra, Neukum fill normalised by the octaves' saturated density, ejecta cutoff covers the rim wobble, cap spiral about the tilted pole, atmosphere label follows a pressure override | Earth export (height, albedo, AO, normal, roughness, water mask, emission) byte-identical to main at water loss 0.5 and 0.35; rocky roughness parity case; Mars cap roughness 0.80; `pressure_override_restores_liquid_water_and_greenhouse` | 16.4 | cc:完了 [88af597, 1be10ae] |
| 16.7 | MARS's ice caps: many thin, broken troughs and a ragged edge (`rk_cap_troughs`) instead of three smooth spiral arms | Both poles, winter, another seed and the exported albedo looked at; TITAN identical, EARLY MARS keeps its sea ice | 16.6 | cc:完了 |

---

## Phase 17: Blender Cloud Close-ups

Close Blender renders of R's `planet_risa_06` preset showed clusters of small, hard, dark-rimmed blobs, and `cloud_density.exr` read as flat white patches with holes punched in them. The export now stages clouds at the equirect pixel's footprint, resolved cumulus are domes, and the bridge samples and erodes the map at its own scale with distance-aware billows and relief.

Plan: [docs/plans/2026-10-24-001-fix-blender-closeup-clouds-plan.md](docs/plans/2026-10-24-001-fix-blender-closeup-clouds-plan.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 17.1 | Staged cloud columns use the equirect pixel (`pi / N`) as the synthesis footprint instead of the cube texel | `staged_cloud_faces_carry_no_detail_finer_than_the_equirect_pixel` (roughness 0.0206 vs direct 0.0223; texel footprint 0.0251) | 15.4 | cc:完了 [af4f9be] |
| 17.2 | Resolved cumulus domes: optical depth `exp(0.8 hi)` of the fine band, normalized to the cloudy mean, gated by the breakup weight | `synthesized_cloud_amount_does_not_depend_on_export_resolution`; zoom-20 preview close-ups unchanged apart from brighter cumulus tops | 15.7 | cc:完了 [af4f9be] |
| 17.3 | Bridge: cubic density sampling, Scale = four map texels per billow cell (set by Drive Clouds), octaves fade by camera distance, Erosion 0.5, relief distance eased from 0.002 to ~2 km up close | Headless Cycles before/after of the preset at 600 km, 2500 km and globe; images in project files `blender-closeup/` | 14.6 | cc:完了 [cac89ff] |
| 17.4 | Tooling: `cloud_capture --file PLANET.json`, `planet_capture --export FACE_RES`, `scripts/cloud_eval/render_bridge.py` (headless Cycles through the bridge) | Preset reproduced headless at 8K | - | cc:完了 [fe9faf8, d8ead00] |
| 17.5 | Exported cloud heights: base and thickness mix the pixel's layer geometry by the optical weights of the cloud at a 25 km footprint, plus 0.1 of the pixel's own low and deep mass; clear texels carry the surrounding heights. Mixed at the pixel, holes in a resolved low deck showed the cirrus above and heights jumped up to 12 km between 16K neighbours | `exported_cloud_heights_stay_continuous_where_the_fine_band_resolves` (16K band, neighbours within 2x optical depth: p99.9 step 3.65 -> 1.06 km, steps over 3 km 3783 -> 17 of 1.97M; clear edge texels filled 942/943) | 17.1 | cc:完了 |
| 17.6 | Exported clouds are cut only from fine-band octaves resolved at two pixels (`cs_magnified`, set by the export entry points): fill holes, their margins and domes, ragged cluster and cell edges; nearly full decks stay whole from fill 0.7-0.9. Preview unchanged ([plan](docs/plans/2026-10-25-001-fix-noisy-cloud-blobs-plan.md)) | `exported_clouds_are_not_cut_at_one_pixel_and_keep_their_cover` (8K tropics: roughness 0.024 vs 0.25, cover 0.263 both); preset ITCZ band roughness 0.207 -> 0.019; Cycles before/after at 200, 500, 600 and 2500 km, globe unchanged; images in project files `blender-noisy-blobs/` | 17.2 | cc:完了 [6778fec] |
| 17.7 | Exported cloud heights: low and deep layers mix by optical weight; the cirrus layer's base and thickness take over where cirrus dominates (`CLOUD_CIRRUS_HEIGHT_SWITCH` 0.2-0.8 of the optical weight) instead of a weighted mean that put thin low cloud under a trace of cirrus at 2-5 km. Optical depth unchanged | `exported_cloud_heights_stay_continuous_where_the_fine_band_resolves` (16K band: base 3-7 km at 56592 -> 14602 of 2.28M cloudy columns; steps over 3 km 0 -> 107 of 2.23M, p99.9 0.75 -> 0.97 km; switch 0.4-0.6 gave 648) | 17.5 | cc:完了 [b507812] |

## Phase 18: Export Progress

The export bar showed `EXPORT 104%`: the step total missed the 8K meso terrain and emission tiles. Exports now send a step plan and a weighted, monotonic fraction; the panel shows the steps as a checklist with time remaining.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 18.1 | `ProgressTracker` runs a planned step list (`plan_export_steps`) with per-step weights; fraction clamped to [0, 1] and never decreasing; file writes report rows through materialization checkpoints | `progress_stays_within_one_and_never_decreases_when_steps_overshoot`, `progress_plan_follows_selected_layers` | - | cc:完了 [e7fc644] |
| 18.2 | Export panel: todo-style step list (done / running with % / pending), elapsed and smoothed time remaining; status bar `EXPORT n% · ~ETA LEFT` | `remaining_time_extrapolates_and_formats` | 18.1 | cc:完了 [e7fc644] |

## Phase 19: Distribution

Planet Gen could only be run by building it with Rust and OpenEXR. Tagged releases now publish installable bundles for Windows, macOS and Linux plus the Blender add-on, and the README leads with downloads. Release steps: [docs/RELEASING.md](docs/RELEASING.md).

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 19.1 | `release.yml`: tag `vX.Y.Z` builds a Linux tarball (ubuntu-22.04, static vcpkg OpenEXR), macOS arm64 `.dmg` (static, ad-hoc signed), Windows zip (exe + OpenEXR DLLs), Blender 4.2+ extension and 4.1 legacy zips; drafts a release with CHANGELOG notes and SHA256SUMS. `build.rs` emits pkg-config link flags after the writer for static linking | PR #22 run: every bundle smoke-tested with `--version`; Linux `ldd` only libc/libstdc++, macOS `otool -L` only system libraries | - | cc:完了 [254f4f4] |
| 19.2 | Onboarding: MIT `LICENSE`, README download / first planet / troubleshooting, CONTRIBUTING, issue templates, `--version`/`--help`, no console window on Windows, Cargo metadata and `default-run` | README sections render; CI green on all platforms | - | cc:完了 [254f4f4] |
| 19.3 | First release v0.3.0 | Draft release with all bundles | 19.1 | cc:TODO |
| 19.4 | Open: macOS notarization and Windows signing (paid certificates), Intel macOS / Linux ARM builds, `docs/research` artifacts (215 MB) out of the clone, licence for `reference/` images | R's call | - | cc:TODO |

## Phase 20: Giant Planets, Icy Worlds and Rings

Every planet rendered as a terrain and mass stopped at 10 M⊕; icy moons were grey regolith and the rings were drawn only off the disk with their own tilt. Giants now get an envelope and a banded cloud deck, airless worlds beyond the frost line get ice crusts, and the rings lie in the equator in front of and behind the planet.

Plan: [docs/plans/2026-10-28-001-feat-giants-icy-worlds-rings-plan.md](docs/plans/2026-10-28-001-feat-giants-icy-worlds-rings-plan.md) · Research: [docs/research/giant-planets-icy-worlds-rings.md](docs/research/giant-planets-icy-worlds-rings.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 20.1 | Research: experts and sources on giant clouds, jets, vortices, ring radiative transfer and icy surfaces; requirements and plan | Research doc, requirements R1-R9 | - | cc:完了 [78fff04] |
| 20.2 | Physics: envelope (AUTO 3-5 M⊕, override), Chen & Kipping radius, 1-bar gravity, T_eff with internal heat, H2 scale height, ice-giant fraction, `PlanetType::GasGiant`/`IceGiant`; mass to 4000 M⊕ | `solar_system_giants_match_their_sizes_and_temperatures`, `giant_scale_heights_follow_hydrogen`, `rocky_worlds_have_no_envelope` | 20.1 | cc:完了 [d0896c1] |
| 20.3 | Cloud deck (`giant.wgsl`, preview and export albedo): Rhines bands, zonal jets, sheared turbulence, vortices and great spot, polar cyclones or hexagon, Sudarsky classes, ice-giant methane palette, Jupiter/Saturn photometry, hot-deck glow | Geometric albedo RGB vs Mallama 2017: Jupiter 0.52/0.50/0.40 (0.50/0.54/0.44), Saturn 0.57/0.49/0.34 (0.57/0.50/0.34), Uranus 0.22/0.49/0.55 (0.20/0.49/0.56), Neptune 0.20/0.47/0.54 (0.18/0.44/0.56) | 20.2 | cc:完了 [d0896c1] |
| 20.4 | Rings: equatorial plane, composited over the disk, Saturn C/B/Cassini/A optical depth with seeded gaps, thin-layer reflection and transmission, planet shadow on rings and ring shadow on planet; Ring density replaces opacity, ring tilt removed | RINGED and SATURN before/after in project files `giants-icy-rings/` | - | cc:完了 [d0896c1] |
| 20.5 | Icy crusts: ice crust AUTO beyond 1.2-1.8 frost lines, age-darkened ice, lineae and chaos, grooved terrain, fresh-crater ice, brighter photometry | `icy_moons_get_an_ice_crust`; Europa 0.67, Ganymede 0.43, Callisto 0.22 (green geometric albedo; targets 0.67, 0.43, 0.20) | 20.2 | cc:完了 [d0896c1] |
| 20.6 | Controls and presets: Envelope and Ice crust overrides, planet-file fields; JUPITER, SATURN, URANUS, NEPTUNE, HOT JUPITER, EUROPA, GANYMEDE, CALLISTO | Earth preview captures and export (albedo, clouds) byte-identical to main at water loss 0.5 and 0.35 | 20.3, 20.5 | cc:完了 [d0896c1] |
| 20.7 | R's review: storm swirl moved points by its tangent-plane rebuild even at zero twist (straight seams near vortices), now moves by the twist offset; Distance down to 0.01 AU; WARM JUPITER preset at 1 AU with tan class II belts | Seams gone in R's planet file at 1536 px; geometric albedos of Jupiter, Saturn, Uranus, Neptune and HOT JUPITER within 0.001 of 20.3; Earth and RINGED captures byte-identical | 20.3 | cc:完了 [bde606d] |

## Phase 21: Browser Version

The app also builds for WebAssembly + WebGPU and is published to GitHub Pages from `main`. WebGL cannot run it: every layer comes from compute shaders.

Plan: [docs/plans/2026-12-23-001-feat-browser-version-plan.md](docs/plans/2026-12-23-001-feat-browser-version-plan.md) · Notes: [docs/WEB.md](docs/WEB.md)

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 21.1 | Async GPU readbacks and export; platform modules for jobs, files, EXR and ZIP; browser entry point, downloads, failure screen | wasm32 clippy clean; `rows_generated_in_order_match_the_worker_threads`; desktop tests unchanged | - | cc:完了 [c7abe7b] |
| 21.2 | `pages.yml` builds the site with trunk on pull requests and publishes `main`; docs | Workflow green on the PR | 21.1 | cc:完了 |
| 21.3 | R: set Settings > Pages > Source to GitHub Actions, then check on real GPUs in Chrome, Safari and Firefox | Site loads, planet renders, 2K export downloads | 21.2 | cc:WIP (Chrome on an RTX 4090 checked; Safari and Firefox open) |
| 21.4 | Chrome lost the GPU 30 s after loading (R, RTX 4090): `diagnose` rebuilt every storm in each inlined support lookup and never finished compiling. Storms are built once per loop pass; map views are a separate pipeline; weather transport is submitted 8 passes at a time | Every pipeline compiles in Chromium (`diagnose` 0.4 s); desktop images identical to the pixel | 21.1 | cc:完了 |
| 21.5 | The planet shader hung the NVIDIA driver in Chrome too: cloud noise is computed once, limb and disk share one volume pass, and every view is its own pipeline, built when first opened; a note shows while the first start compiles | Planet, clouds, map views and 1K/2K export work in Chrome on an RTX 4090; desktop views unchanged | 21.4 | cc:完了 |

## Phase 22: Quick Improvements

Small, independent improvements before the next long feature, in order of effort.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 22.1 | Undo and redo over whole planet files (`history.rs`); an undo rebuilds only terrain, weather or the view | `undo_and_redo_walk_the_recorded_steps`, `rebuild_is_the_least_work_that_shows_the_change` | - | cc:完了 |
| 22.2 | SAVE IMAGE: the view at 2048 px or more through the interactive pipeline | `captured_image_shows_what_the_preview_renders` | - | cc:完了 |
| 22.3 | Open planet files by drop and command-line argument | File argument loads in the app | - | cc:完了 |
| 22.4 | UI fixes: sliders keep out-of-range values (URANUS, MERCURY), ⊕ and ● glyphs, two-row view bar, Ctrl shortcuts after slow frames, messages expire when idle | `showing_a_slider_keeps_a_value_outside_its_range`, `body_text_has_every_symbol_the_labels_use` | - | cc:完了 |
| 22.5 | README screenshots retaken, giants and moons added | Screenshots match the UI | 22.4 | cc:完了 |
| 22.6 | Small: copy a link that opens the planet in the browser version | `every_preset_survives_a_link`; opened in Chromium | 21.4 | cc:完了 |
| 22.7 | Small: start with the sun in front of the planet (now a thin crescent) | `PlanetFile` and app defaults: azimuth 50°, elevation 20° | - | cc:完了 |
| 22.8 | Small: Linux ARM and Intel macOS builds in `release.yml` | Bundles pass `--version` | - | cc:完了 |
| 22.9 | Medium: planet styles: haze layer (`haze`, `haze_tint`) with VENUS and TITAN; ARCHEAN, PANGEA and DESERT presets; sand seas | `haze_hides_the_ground_and_reaches_past_the_limb`, `venus_is_hot_and_titan_keeps_a_cold_nitrogen_sky`; EARTH identical to the byte | - | cc:完了 |
| 22.13 | Medium: SNOWBALL renders brown rock with thin cloud instead of an ice-covered planet | `ice_envelope_buries_relief_and_obeys_mass_balance`; EARTH and MARS identical to the byte | - | cc:完了 |
| 22.10 | Medium: turntable image sequence from the current view (`turntable.rs`), a folder on the desktop and a ZIP in the browser | `last_frame_leads_back_to_the_first`, `planet_turns_eastward_about_its_tilted_pole`; run in the app and in Chromium | 22.2 | cc:完了 |
| 22.11 | Large: physically based atmosphere (scattering tables, Hillaire 2020), [plan](docs/plans/2026-12-24-001-feat-physical-atmosphere-plan.md) | `skylight_matches_earth_from_noon_to_dusk`, `ozone_keeps_twilight_blue`, `twilight_reaches_past_the_terminator` | - | cc:完了 |
| 22.12 | Large: finer rivers and valleys (`rivers.rs`), [plan](docs/plans/2026-12-24-002-feat-rivers-plan.md) | `all_land_drains_to_the_sea_and_rivers_grow_downstream`, `rivers_cut_valleys_while_land_keeps_its_shape`, `the_river_map_follows_rivers_across_faces_and_ends_at_the_sea` | - | cc:完了 |
| 22.15 | Medium: more planet styles: EARLY MARS, EYEBALL, LAVA WORLD (magma ocean), SUB-NEPTUNE and IO (sulphur) presets | `a_close_star_melts_the_day_side_and_the_night_side_keeps_glowing_cracks`, `new_worlds_are_what_their_names_say`; seven older presets identical to the byte | 22.9 | cc:完了 |
| 22.16 | Small: the emission map holds magma and the lava glow of plate boundaries, lit from the star's direction in the view | `exported_magma_glows_below_the_star`, `the_star_stands_over_the_point_that_faces_the_light`, `tile_local_gpu_maps_match_monolithic_output` | 22.15 | cc:完了 |
| 22.17 | Medium: VOLCANIC lights up whole continents, because its glow follows any steep ground; follow the real plate boundaries instead | Glow only along boundaries, preview and export alike | - | cc:完了 |
| 22.14 | Large: mantle convection (9c, `mantle.rs`), [plan](docs/plans/2026-12-25-001-feat-mantle-convection-plan.md) | `plates_open_over_hot_rock_and_close_over_cold_rock`, `plume_volcanoes_trail_along_the_motion_of_their_plate`, `continents_drift_over_a_living_mantle`, `without_mantle_flow_plates_are_as_before` | - | cc:完了 |

## Phase 23: Clouds Closer to Real Planets

A review of the cloud layers against photographs and measurements, from Earth to dense atmospheres to giants. Findings, sources and numbers: [docs/cloud-planets-review.md](docs/cloud-planets-review.md).

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 23.1 | Earth-like: fronts looked up at a displaced point (230/110/40 km), broken tails, optical depth of layered cloud varies within the deck | Cloud cover of seeds 42 and 7 within 0.01 of before; no straight bars | - | cc:完了 [dd7cf50] |
| 23.2 | Dense air: `dense_air` (1.5 to 40 bar) weakens storms, closes and streaks the decks; HOTHOUSE at 8 bar; Venus's Y | `thick_air_quiets_the_storms_and_narrows_the_hadley_cells` | - | cc:完了 [dd7cf50] |
| 23.3 | Giants: filtered, folded belts, bandlets, festoons, spot wake, grouped methane clouds | Geometric albedos of Jupiter, Saturn, Uranus and Neptune within 0.04 of Mallama 2017 | - | cc:完了 [dd7cf50] |
| 23.4 | Winds and weather solver follow the air pressure: cell width, jets, contrast, rain and cloud, [plan](docs/plans/2026-12-25-005-feat-wind-pressure-plan.md) | `heavy_air_slows_the_wind_and_breaks_it_into_narrower_belts`; Earth at 1 bar unchanged | 23.2 | cc:完了 |
| 23.5 | Snow, sea ice, plants, erosion, rivers and glaciers follow the air pressure, in the preview and in exports, [plan](docs/plans/2026-12-25-006-feat-ground-pressure-plan.md) | `ground_climate_follows_the_air_pressure`; EARTH, MARS and MOON unchanged | 23.4 | cc:完了 |
| 23.6 | Rivers and glaciers get their rain from the simulated winds: rain shadows, wet windward coasts, dry interiors (`rivers/rain.rs`), [plan](docs/plans/2026-12-25-007-feat-river-rain-plan.md) | `mountains_are_wet_before_the_wind_and_dry_behind_it`, `rain_fades_with_the_distance_from_the_windward_coast` | 23.5 | cc:完了 |
| 23.7 | Sea ice has its own ragged outline on every seed (`climate_sea_ice_eddies`) instead of one rounded square around each pole | `ice_envelope_buries_relief_and_obeys_mass_balance` compares two seeds; OCEAN reviewed on four seeds; weather and land unchanged | 23.5 | cc:完了 |
| 23.8 | Straight cloud bars: the rear edge of cold fronts ramps over a third of the radius, streaks sway and layered cloud in systems frays at 40-150 km | EARTH on seeds 42, 7 and 99, ARCHEAN and HOTHOUSE reviewed; mean opacity within 0.003 of before | 23.1 | cc:完了 |
| 23.9 | Glacier lakes are fewer and larger: at least four cells, near mountains or the old ice edge, on thawed and rainy ground, [plan](docs/plans/2026-12-25-007-feat-river-rain-plan.md) | EARTH 1437 to 130 lakes, PANGEA 2139 to 8; `lakes_are_never_tiny_nor_on_frozen_or_dry_ground` passes | 23.6 | cc:完了 [2cba73c] |
| 23.10 | Rivers reach the sea: small basins below sea level fill, spill over or keep a lake that fits their water (`rivers/inland.rs`); lakes look like water, [plan](docs/plans/2026-12-25-008-feat-rivers-reach-sea-plan.md) | `a_river_runs_through_its_lake_to_the_sea`, `a_dry_hollow_keeps_a_lake_that_its_water_can_feed` | 23.9 | cc:完了 |
| 23.11 | Faster rivers after the RTX 4090 check: one trace a round, all cores, short pauses in the browser; no glacier lakes on dry plains; smooth lake ice up close, [plan](docs/plans/2026-12-25-008-feat-rivers-reach-sea-plan.md) | EARTH 7.7 to 3.9 s and DESERT 16.5 to 5.8 s on 4 cores; DESERT 149 to 6 glacier lakes, EARTH 62 to 58 | 23.10 | cc:完了 |

## Phase 24: Ice and Air

R's order of 2026-12-25: glaciers and fjords, then the composition of the atmosphere.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 24.1 | Glaciers, fjords and lakes (`rivers/glaciers.rs`), [plan](docs/plans/2026-12-25-002-feat-glaciers-plan.md) | `ice_opens_fjords_and_leaves_lakes_above_the_sea`, `snow_outlasts_the_summer_near_the_poles_and_on_high_ground`, `hot_worlds_have_no_ice_age`; EARTH with Glaciers 0 identical to the byte | 22.12 | cc:完了 |
| 24.2 | Atmosphere composition: choose gases and their concentrations (`gases.rs`), [plan](docs/plans/2026-12-25-003-feat-gases-plan.md) | `greenhouse_tells_the_solar_system_apart`, `the_typical_air_changes_nothing_when_chosen`; AUTO identical to the byte | 24.1 | cc:完了 |
| 24.3 | Rivers wind instead of following the grid's squares (R's feedback) | `a_bent_grid_finds_its_own_cells` | 22.12 | cc:完了 |
| 24.4 | One edge for all water: the river map holds smooth quantities (size and nearness of rivers, share of lakes) instead of edges, and the shaders draw the edges as sharp as the picture (`water_edges.wgsl`); low land no longer rounds to below the sea in the fine tiles | `a_shore_on_the_coarse_river_map_is_smooth_across_faces`, `low_valleys_stay_above_the_sea_in_16_bits`; R's planet 983484686 and EARTH before/after | - | cc:完了 |
| 24.5 | Leftovers of 24.4 from the RTX 4090 check: a B-spline instead of a Catmull-Rom filter for the river map, whose blur the map takes off beforehand, and nearness to a river's water instead of its middle; hollows below sea level that slip between the points of the river network are filled | `thin_rivers_have_no_gaps_on_the_coarse_map` (14 % of the places along rivers were dry before), `hollows_that_slip_between_the_points_of_the_network_are_filled`; EARTH, DESERT and planet 983484686 before/after | 24.4 | cc:完了 |

## Phase 25: Detail Where the Camera Looks

[Plan and measurements](docs/plans/2026-12-25-004-feat-visible-detail-plan.md). Drawing already covers only the visible pixels; terrain has the same detail at every zoom.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 25.1 | Lighter drawing while the view moves (`draft_view.rs`): half size on a GPU slower than 25 frames a second, full size once settled | `a_slow_gpu_draws_drafts_until_the_view_settles`, `a_fast_gpu_never_draws_drafts`; dragged and zoomed in the app | - | cc:完了 |
| 25.2 | Sharp terrain on zoom (`terrain_detail.rs`): a cache of fine tiles over the coarse planet, only where visible | `preview_gpu_tiles_sharpen_a_closeup_across_a_cube_edge_and_keep_its_shape`, `the_atlas_holds_every_view_it_is_asked_for`; zoomed-out captures identical to the byte; Chrome compiles the shader | 25.1 | cc:完了 |
| 25.4 | Frames are timed by the GPU's own clock (`gpu::PassTimer`), because the app notices a finished frame up to three screen refreshes late and took an RTX 4090 for a slow GPU; drafts that turn out quick bring full size back during the drag | `a_fast_gpu_never_draws_drafts` with the times measured on the 4090, `quick_drafts_bring_full_frames_back_during_the_drag`; dragged in the app on lavapipe | 25.1 | cc:完了 |
| 25.3 | Perspective camera for animations, using the tile cache | - | 25.2 | cc:TODO |

## Phase 26: Speed

Heavy steps made faster, by less work first and by small learned models where that is not enough. The result may differ from the full computation but must look as believable.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 26.1 | At full Structure the weather solver moves the air on a 128 px grid (`weather::transport_resolution`); the published fields stay at 384 px | 15 presets look alike at 96, 128 and 256 px, EARTH also at 384 px; 154 s to 8.3 s on lavapipe | - | cc:完了 |
| 26.2 | Experiment: a small network adds erosion detail, taught by an offline simulation too slow for the app; weights run in WGSL | Before/after pictures for R's review, no app change | - | cc:TODO |
| 26.3 | Idea (R, 2026-12-25): render animations here at high resolution from a camera imported from Blender, or linked live to its camera | Requirements first | 25.3 | cc:TODO |
| 26.4 | Relief that reads from orbit: the preview lights slopes as steep as real mountainsides, restored from the 13 km height map by the roughness of eroded land (`compute_terrain_normal`), on a ring of points instead of a cross; carved valleys are rounded (`rivers::rounded`) | EARTH, PANGEA, DESERT, SNOWBALL, VOLCANIC show relief from globe to zoom 16; no square pattern; MOON and MARS keep their look (mean change under 0.5 levels) | - | cc:完了 |
| 26.5 | Rivers without a grid: water runs between points scattered evenly over the sphere, linked where their Voronoi cells touch (`rivers/mesh.rs`), and drawn rivers wind between them | Links and rivers favour no direction; EARTH, DESERT, ARCHEAN, PANGEA, SNOWBALL and EARLY MARS reviewed; not slower than the grid | 26.4 | cc:完了 |
| 26.6 | Close-up relief that looks eroded: gullies run down the slopes of the finished terrain, from 40 km apart to the finest the resolution holds (`gullies.wgsl`), in place of the finest noise octaves, in preview tiles and exports. Rivers are traced on 768 px relief at every resolution (`RiverNetwork`) | DESERT, EARTH and ARCHEAN reviewed at zoom 1 to 24; MARS unchanged; preview and export carve one network | 26.5 | cc:完了 |
| 26.7 | First start without a freeze: the planet's shader compiles in the background (`pipeline_build.rs`), and a smaller one without clouds and unused planet types (`WITH_*` in `preview_cubemap.wgsl`) draws the planet until it is ready | `the_first_picture_shows_the_same_planet_without_clouds`; run in the app and in Chromium on software GPUs | - | cc:完了 |
| 26.8 | Cloud synthesis runs once per pixel and view, in a pass of its own, instead of twice in every frame (`fs_cloud_columns`), [plan](docs/plans/2026-12-26-001-feat-cloud-columns-plan.md) | `kept_clouds_look_the_same_as_newly_drawn_ones`; EARTH, HOTHOUSE and EYEBALL within one level of 255 on 99.9 % of the pixels; EARTH turns in 3.2 to 3.8 ms on an RTX 4090 | - | cc:完了 [PR #60] |
| 26.9 | Light through the clouds' real shape, with density profiles per layer, [plan](docs/plans/2026-12-26-001-feat-cloud-columns-plan.md) | Before/after pictures for R's review | 26.8 | cc:完了 [PR #62] |
| 26.10 | The scattered points that rivers run between are kept while the seed stays (`MeshCache`), dropped river work ends at its next pause (`Pending::compute`), and the notice names the step and shows a bar (`Progress`) | Carved terrain and river map identical to the byte on EARTH and DESERT; `progress_only_grows_while_rivers_carve` | - | cc:完了 |
| 26.11 | Storm controls that shape the clouds: every storm asked for where the climate allows any (`storm_obstacle`), whole at low Coverage and in dry air, larger and with clearer bands; Storm count and Storm size also set a giant's vortices; SHOW NEXT turns the view to a storm | `a_climate_gives_all_the_requested_storms_or_none`, `storm_controls_set_count_size_and_intensity`; before/after pictures for R's review | - | cc:完了 |
| 26.12 | Hydraulic erosion removed (R, 2026-12-26): water moved too few texels to form valleys, so it cut unconnected scratches; rivers, glaciers and gullies took over its work | `planets_saved_with_the_former_hydraulic_erosion_still_load`; pictures with and without, 8 presets measured | - | cc:完了 |

## Phase 27: Light from Published Photometry

R's idea (2026-12-25): better rendering from the research behind physically based planet renderers, in three steps.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 27.1 | Hapke light on airless worlds (`rk_regolith_light` in `rocky.wgsl`), [plan](docs/plans/2026-12-26-002-feat-regolith-light-plan.md) | `regolith_light_gpu_follows_the_moons_phase_curve`; EARTH identical to the byte | - | cc:完了 |
| 27.2 | Auroras (`aurora.rs`, `aurora_glow` in `preview_cubemap.wgsl`), [plan](docs/plans/2026-12-26-003-feat-auroras-plan.md) | `auroras_glow_over_the_night_side_in_the_colours_of_the_air`, `earth_glows_where_and_as_high_as_measured`; planets without auroras identical to the byte | 27.1 | cc:完了 |
| 27.3 | Atmospheres in layers (`air_layers.rs`, `composite_high_layers` in `preview_cubemap.wgsl`), [plan](docs/plans/2026-12-26-004-feat-air-layers-plan.md) | `layers_stand_where_they_were_measured`, `high_layers_brighten_the_edge_of_the_night_side`; planets without layers identical to the byte | 27.2 | cc:完了 |
| 27.4 | A star with temperature and size (`star.rs`), a camera near the planet (`camera.rs`) and the sun's disk seen through the air (`star_disk`, `star_glare` in `preview_cubemap.wgsl`), [plan](docs/plans/2026-12-26-005-feat-sun-and-camera-plan.md) | `a_near_camera_sees_the_ground_and_the_sun_where_they_are`, `an_old_star_colour_becomes_a_star_that_gives_the_same_light`; dawns on EARTH, MARS, EYEBALL and SATURN reviewed | 27.3 | cc:完了 |

## Phase 28: Simpler Controls

R (2026-12-26): the app looks like "too much" at first sight; numbers should drag as in DaVinci Resolve or Blender.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 28.1 | Numbers drag left and right in small steps, ten times finer with Ctrl, and still open for typing on a click (`ui/number_box.rs`) | `ui::number_box` tests; dragged in the desktop app and in Chromium | - | cc:完了 |
| 28.2 | Simple and advanced controls: one switch, simple at first start, nothing changed stays hidden without a notice (`Param::advanced`, `widgets::leave_out`) | `simple_controls_leave_out_advanced_rows_and_count_the_changed_ones`; screenshots for R's review | 28.1 | cc:完了 |
| 28.3 | Controls that need moving plates are grey on planets without them and on giants, with a note that says why (`scene::plate_controls`) | `plate_settings_shape_the_ground_only_on_gpu_terrain_with_plates`; checked in the app on EARLY MARS | 28.2 | cc:完了 |
| 28.4 | The sun controls of the dawn work sorted in: Star and DAY, DAWN, DUSK simple; Star size, Exposure, Lens glare and Camera height advanced | README pictures retaken | 28.2 | cc:完了 |
| 28.5 | Preview quality in three steps (512, 768, 1024) replaces the five viewport resolutions, as an advanced control | EARTH and PANGEA compared at 512 to 2048: under 0.7 % apart; `the_address_names_a_preview_quality_or_size` | 28.2 | cc:完了 |
| 28.6 | Continents are blocks of crust that ride on the plates (`continents.rs`, `crust_depth` in `plates.wgsl`), so Continents, Size variety and Continent scale set number, sizes and total area of the landmasses, with plate history and mantle flow too | `continent_controls_set_the_landmasses_of_gpu_terrain`, `continents_stay_apart_and_cover_the_same_share_of_the_globe` | 28.3 | cc:完了 |

## Phase 29: Live Link to Blender

R (2026-12-26): no manual refresh in Blender, planet settings and camera from Blender, and a planet that lights the scene there. [Plan](docs/plans/2026-12-26-006-feat-live-blender-link-plan.md), one PR per step.

| Task | 内容 | DoD | Depends | Status |
|------|------|-----|---------|--------|
| 29.1 | Live maps: the app sends small maps after every change (`bridge.rs`), the add-on puts them on a planet with clouds (`blender_addon/live.py`) | `preview_gpu_a_changed_planet_reaches_a_connected_client`; a preset clicked in the app shows in an open Cycles and EEVEE viewport | - | cc:完了 |
| 29.2 | Light from the planet: a hidden low-resolution globe, an air shell colored by the app's sky tables, a sun lamp, a star map | A chrome ball beside the planet reflects it in Cycles | 29.1 | cc:TODO |
| 29.3 | Planet settings in Blender's sidebar | A slider in Blender changes the planet in both | 29.1 | cc:TODO |
| 29.4 | Linked camera, with true perspective in the app (25.3) | The app shows Blender's view of the planet | 29.1, 25.3 | cc:TODO |
| 29.5 | Final render in layers, and animations (26.3) | Planet, stars and sun come as separate layers | 29.4 | cc:TODO |
