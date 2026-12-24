---
title: Physically based atmosphere
type: feat
status: completed
date: 2026-12-24
origin: Plans.md 22.11
---

# Physically based atmosphere

## Problem

The sky was already ray marched, but it held only light that had scattered
once. The rest was filled in by hand: a fixed grey ambient term on the ground,
a constant blue skylight on clouds, a special case that kept snowball planets
white. Clouds seen through the limb turned yellow, where photographs of Earth
show a blue-white rim, and twilight had no colour of its own.

## Approach

Hillaire (2020), "A Scalable and Production Ready Sky and Atmosphere Rendering
Technique", adapted to a planet seen from outside:

- `src/atmosphere.rs` computes three small tables whenever the air changes:
  sunlight by height and sun elevation, light scattered more than once, and the
  sky's irradiance on level ground.
- They are computed on the CPU in about 0.1 s and only when an input changes.
  A compute shader would add to the pipelines a browser has to compile.
- `preview_cubemap.wgsl` reads the tables. The sunlight lookup replaces a
  six-step loop inside every step of the view ray, so the view ray now takes 16
  steps and places them where the air is densest.
- Skylight replaces the ambient term, tints clouds through twilight, reflects
  in water, and makes the snowball special case unnecessary.
- Ozone absorbs in a layer about 25 km up. Only nitrogen air over liquid water
  without organic haze has it, because it needs the oxygen of photosynthesis.

## Choices worth knowing

- **Ozone colours.** The usual coefficients are for 680, 550 and 440 nm. On a
  display whose red is near 610 nm they turn twilight magenta. Ours are scaled
  by ozone's cross section near the display's own colours.
- **Exposure.** Clouds are drawn about 2.7 times as bright as a white surface.
  Ground and air on worlds with air are now exposed 1.5 times brighter, so the
  air in front of the clouds is no longer too faint to look blue.
- **Mars.** Multiple scattering brightens dust, so its optical depth moved from
  0.4 to 0.25, a clear season, which keeps the dark regions visible.

## Checks

- Vertical transmittance equals the analytic value.
- Skylight on the ground against Earth: noon 8% of the sunlight, sunset and
  6 degrees below the horizon within a factor of 2.5 of the measured twilight.
- Airless worlds render as before, within one 8-bit level.

## Left out

- Textures are exported without air, as before.
- Refraction, the Moon-red light of an eclipse, and scattering by a planet's
  own colour of ground (a mean albedo of 0.3 is used).
