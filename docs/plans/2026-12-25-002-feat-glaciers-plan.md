---
title: Glaciers, fjords and lakes
type: feat
status: completed
date: 2026-12-25
origin: Plans.md Phase 23
---

# Glaciers, fjords and lakes

## Problem

Cold coasts were as smooth as warm ones. Ice existed only as a white cover that
changes with the climate, and never shaped the ground.

## Approach

`src/rivers/glaciers.rs` runs after the river valleys, on the same grid of 512
cells per cube face, so preview and export agree.

1. **Snow balance.** Snow of a year less summer melt, the balance that
   `climate.wgsl` uses for ice caps, for a climate 10 °C colder than today.
2. **Flow.** Ice follows the drainage network to the sea and melts on the way. A
   glacier ends where all of it has melted.
3. **Cutting.** Depth grows with the ice flux, between steep walls and close to
   the sea. Ice that is frozen to its bed (below about -40 °C) cuts nothing.
4. **Fjords and lakes.** Ice cuts below the ground ahead of it. The sea fills the
   troughs it can reach, no more than about 200 km inland; other hollows on the
   way of large glaciers fill up to their outlet.
5. **Today's glaciers.** The same flow in today's climate, drawn between mountains
   into the third channel of the river map.

## Choices

- A setting of its own, **Glaciers**, 1 for new planets and 0 for saved planets and
  links from before it, which keep their terrain.
- Troughs are as wide as a cell (20 km), wider than real ones (5 km), like the rivers.
- Ice follows the rivers' network. A real ice sheet flows across low divides.

## Limits

- Lakes are flat in the height map and coloured in the albedo, but the water mask
  and the roughness map do not hold them, as for rivers.
- Ice ages do not lower the sea or press the crust down.
