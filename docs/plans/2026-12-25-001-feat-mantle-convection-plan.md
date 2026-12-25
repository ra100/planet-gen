---
title: Mantle convection drives the plates
type: feat
status: completed
date: 2026-12-25
origin: Plans.md 9c and 22.14
---

# Mantle convection drives the plates

## Problem

Plates had random centres and random Euler poles, and hotspots random places.
Nothing connected them: ridges, trenches, continents and volcanoes fell where
the dice put them.

## Approach

`src/mantle.rs` works on the CPU and takes about 45 ms.

1. **Pattern.** The Swift-Hohenberg equation, a reduced model of
   Rayleigh-Bénard convection near its onset, solved in spherical harmonics up to
   degree 16. A quadratic term makes round hot plumes between linked cold sheets,
   as in a mantle heated from within. More plates mean smaller cells.
2. **Flow.** The surface moves away from hot rock, with a divergence proportional
   to temperature.
3. **Plates.** 96 cells merge, neighbour by neighbour, into the wanted number of
   plates. Each merge is the one that adds the least misfit between the flow and
   one rigid rotation, so edges fall where the flow opens or closes. The rotation
   is the one on which mantle drag exerts no net torque.
4. **Continents.** The coldest plates carry them, within their share of the area.
5. **Plumes.** Up to eight volcano chains. Each older volcano lies where its plate
   has carried it.
6. **Time.** With geologic time, continents hold back heat, the pattern drifts,
   and every 25 Myr the plates follow the new flow.

The plates use the seed records that plate history already had, so terrain,
export and the PLATES view needed no new bindings.

## Choices

- A switch, **Mantle flow**, off by default. Planets without it keep every byte.
- A reduced model instead of a 3-D solver: the pattern is what terrain needs.

## Limits

- Size variety has no effect: the flow sets the size of plates.
- Volcano chains use the present motion of their plate, also after a long history.
- Worlds without plate tectonics ignore the switch.
