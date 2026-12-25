---
title: Choose the gases of the atmosphere
type: feat
status: completed
date: 2026-12-25
origin: R's request of 2026-12-25 (Plans.md, Phase 24)
---

# Choose the gases of the atmosphere

## Goal

Pick which gases the air holds and how much of each, and see what follows from
them. Worlds on AUTO stay as they were, to the byte.

## Model (`src/gases.rs`)

Eight gases by volume share: N₂, O₂, Ar, CO₂, CH₄, H₂, He, SO₂.

| Effect | How |
|---|---|
| Height of the air | Scale height goes with 28.97 / mean molar mass |
| Colour of the sky | Scattering per molecule from refractivity; methane absorbs red |
| Greenhouse | Grey model, T = T_eq (1 + 0.75 τ)^¼, one optical depth per gas, water vapour as feedback |
| Ozone | Column goes with the partial pressure of oxygen to the power 0.3 |
| Haze | Organic smog where CH₄/CO₂ is above about 0.1 without oxygen; sulphuric acid from SO₂ |

The greenhouse is fitted to Earth, Mars and Titan within a few degrees. Venus
comes within 200 K, because the model does not know how much light its clouds
reflect. It is applied as a difference: the planet's temperature on AUTO, plus
what the chosen mix adds to the mix that AUTO stands for. That mix is the one of
Earth, Mars, Venus or Titan, by pressure and distance. Between Venus and Mars its
carbon dioxide is solved for the temperature, as weathering of rock would do.

## Limits

- Giants keep hydrogen and helium.
- Clouds stay water clouds, and their amount does not follow the gases.
- Air that would escape or burn is allowed; the Climate tab says so.
- Methane's absorption is one value per colour from Karkoschka (1994), right for
  5 km of gas at 1 bar. Very deep methane air comes out a little too dark.
