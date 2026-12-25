---
title: Winds and weather follow the air pressure
type: feat
status: completed
date: 2026-12-25
origin: docs/cloud-planets-review.md (limits), Plans.md 23.4
---

# Winds and weather follow the air pressure

## Problem

The weather solver ran Earth's circulation at any pressure. Pressure only slowed
the wind a little (pressure^-0.15) and removed the clouds below 0.3 bar. The
synthesized clouds had their own rule for dense air, and it widened the tropical
belt, which holds for Venus only because Venus turns slowly.

## Approach

One set of functions in `src/shaders/climate.wgsl` feeds the wind field, the
weather spin-up, the cloud synthesis and the preview's rain belts.
`src/cloud_synthesis.rs` mirrors the latitudes for the storm catalogue. Every
term is exactly 1 at 1 bar, and pressure counts between 0.1 and 100 bar.

| What | Scaling with pressure | From |
| --- | --- | --- |
| Hadley cell width | p^-0.16, applied as a faster rotation | Chemke & Kaspi 2017 |
| Speed of the overturning | p^-0.41 | Chemke & Kaspi 2017 (its strength) |
| Width of jets and large eddies | p^-0.2 | Chemke & Kaspi 2017 |
| Extra westerly jets near the poles | appear from 1.5 to 5 bar | Chemke & Kaspi 2017 (several jets from 5 bar) |
| Contrast between equator and pole, seasonal swing | p^-0.26 | Derived: four fifths of the narrowing, with width ~ contrast^0.5 |
| Mean wind speed | p^-0.15, as before | ExoPlaSim runs in `docs/research` |
| Rain out of the clouds | p^-0.5 | ExoPlaSim runs in `docs/research` |
| Deep convection | p^-0.4 | Set by eye: the same vapor is a smaller share of a heavier column |
| Drying in sinking air | p^-0.26 | Set by eye: a heavy column cools slowly |

Rotation still decides whether there are jets at all. Below a tenth of Earth's
rotation one cell spans each hemisphere at any pressure, so Venus keeps its wide
cells, and only such slow rotators superrotate.

## Result

EARTH preset, seed 42, 96 px weather, Structure 0. The cell edges are for a
global mean of 15 C.

| Pressure | Trade belt ends at | First jet ends at | Mean wind, before → now | Cloud cover, before → now |
| --- | --- | --- | --- | --- |
| 0.25 bar | 37° | 77° | 0.75 → 0.79 | 0.28 → 0.21 |
| 0.5 bar | 34° | 68° | 0.70 → 0.72 | 0.38 → 0.35 |
| 1 bar | 30° | 60° | 0.66 → 0.66 | 0.40 → 0.40 |
| 2 bar | 27° | 53° | 0.61 → 0.60 | 0.39 → 0.41 |
| 4 bar | 24° | 47° | 0.57 → 0.51 | 0.35 → 0.38 |
| 10 bar | 21° | 40° | 0.50 → 0.41 | 0.30 → 0.36 |

At 1 bar the wind and cloud fields differ from before by at most 0.0001, which
is rounding.

## Limits

- The ground does not feel the smaller contrast yet: snow, sea ice and biomes
  still use Earth's temperature drop from equator to pole at any pressure.
- The solver moves cloud in one layer. It has no upper winds of its own, so
  superrotation stays part of the cloud synthesis.
- Above about 40 bar the runs behind these scalings are idealized, and the wind
  is a guess between them and Venus.

## Sources

- Chemke & Kaspi 2017, "Dynamics of Massive Atmospheres", ApJ
  ([PDF](https://www.weizmann.ac.il/EPS/kaspi/sites/EPS.kaspi/files/publications/Chemke-Kaspi-2017.pdf)):
  an idealized water planet at Earth's rotation, 0.5 to 100 bar.
- ExoPlaSim runs from 0.1 to 10 bar, summarised in
  [docs/research](../research/worldbuildingpasta-climate-research.md).
