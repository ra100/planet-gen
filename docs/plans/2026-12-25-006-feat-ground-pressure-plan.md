---
title: Snow, sea ice and plants follow the air pressure
type: feat
status: completed
date: 2026-12-25
origin: 2026-12-25-005-feat-wind-pressure-plan.md (limits), Plans.md 23.5
---

# Snow, sea ice and plants follow the air pressure

## Problem

The winds and the weather already followed the pressure, but the ground did not.
Snow, sea ice, plants, erosion, rivers and glaciers used Earth's temperature
drop from equator to pole at any pressure, and most of them Earth's rain too.
The exported albedo even kept Earth's rain belts where the preview moved them.

## Approach

The ground uses the functions of `src/shaders/climate.wgsl` that the weather
uses. `climate_temperature` and `climate_ice_surface` now take the pressure as an
argument, so a caller cannot forget it. `src/climate.rs` mirrors them for the
rivers and glaciers, which run on the CPU.

| What | Rule |
| --- | --- |
| Temperature drop from equator to pole, and the swing of the seasons | p^-0.26; the global mean does not move |
| Rain, and snow on ice sheets | p^-0.5 |
| Rain belts of the ice sheets, erosion, rivers and exported albedo | edges move with the circulation cells |

Every term is exactly 1 at 1 bar, and pressure counts between 0.1 and 100 bar.
The sources are those of the
[wind and weather plan](2026-12-25-005-feat-wind-pressure-plan.md).

Users: the preview, the albedo, roughness, normal, emission and ice height maps,
erosion, river valleys, and glaciers.

## Result

Heavy air spreads its warmth, so ice needs a colder planet, and the coldest and
hottest ground come closer. Thin air leaves the poles cold: ice sheets and sea
ice reach further, while the tropics turn warmer and wetter. EARTH, MARS and the
MOON draw the same picture as before, within one level of 255.

## Limits

- Ice sheets, erosion and rivers place their rain belts for Earth's rotation, as
  before. The preview's plants and the exported albedo follow the real rotation.
- Ice does not cool the planet: more snow does not lower the global mean.
- The rain rule comes from runs between 0.1 and 10 bar.
