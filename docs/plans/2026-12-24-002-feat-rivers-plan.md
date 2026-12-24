---
title: Finer rivers and valleys
type: feat
status: completed
date: 2026-12-24
origin: Plans.md 22.12
---

# Finer rivers and valleys

## Problem

The erosion shader moves water one texel per pass and never across a cube face
edge. With 25 passes it roughens slopes, but no valley is longer than a few
texels, and rivers existed only as a tint in local troughs.

## Approach

`src/rivers.rs` works on the CPU, on a grid of 512 cells per cube face (about
20 km on Earth) whose edge cells are shared between faces.

1. **Routing.** A priority flood (Barnes et al. 2014) from the sea upward gives
   every land cell one path to the sea. Lakes drain across their outlet.
2. **Flow.** Rain follows the belts of the erosion shader. Runoff is what does not
   evaporate (Turc-Pike), so deserts have few rivers; frozen ground sheds none.
3. **Valleys.** The stream power law, solved implicitly from the mouths upstream
   (Braun & Willett 2013), in six rounds of routing and cutting.
4. **Rebound.** Crust that loses weight floats higher (0.82 of the eroded rock,
   spread over a few hundred km). Peaks keep their height while valleys deepen.
5. **River map.** Rivers above about 500 m³/s are drawn as smooth lines into a
   cube map of green banks and open water, 1024 texels per face. The preview
   shader and the albedo export both read it.

The change is added to terrain of any resolution, so preview and export share
their large valleys (correlation 0.82 between 768 and 2048 texels per face).

## Choices

- A setting of its own, **River valleys**, on for new planets. The erosion layer
  is off by default and keeps its behaviour.
- Files saved without the setting load as 0 and keep their terrain. Links write
  every setting that an empty file would not give.
- Carving takes about 2 s. It runs on its own thread on the desktop and pauses
  between rounds in the browser. The uncarved terrain shows meanwhile, and
  nothing starts while a slider is held.

## Limits

- River water is a colour: it adds no reflection and is not in the water mask.
- Valleys are 20 km wide at least; finer relief comes from the terrain noise.
- Basins below sea level count as sea, so rivers may end in an inland sea.
