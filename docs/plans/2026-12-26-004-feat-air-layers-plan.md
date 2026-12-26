---
title: Atmospheres in layers
type: feat
status: completed
date: 2026-12-26
origin: R's idea of 2026-12-25, better rendering from published research (third of three steps, after the auroras)
---

# Atmospheres in layers

A High layers slider in the Climate tab, off by default. It adds thin layers high
above the weather. The planet decides which ones it has (`src/air_layers.rs`):

| Layer | Where | From |
|---|---|---|
| Green airglow | 3.8e-7 bar, 97 km on Earth, 10 km thick; night side | Oxygen atoms, or fainter from split carbon dioxide |
| Red airglow | 2.5 times as high, broad and faint | Observed at 150 to 300 km |
| Ice and dust | 5.4e-5 bar, 60 km on Mars | Dusty, thin air; Sefton-Nash et al. 2013 |
| Night-shining clouds | 3.2e-6 bar, 83 km on Earth, from 55° to the summer pole | Water worlds near a solstice; grains of 50 nm (Ann. Geophys. 27, 943, 2009) |
| Upper haze | 2.6 scale heights of the haze above its top, 70 to 90 km on Venus | Acid haze (arXiv 1112.3136) |
| Detached haze | 7 scale heights above the top, near 500 km on Titan | Organic smog (West et al. 2018, arXiv 1804.10842) |

Heights are pressures, so they follow gravity, temperature and air.

`composite_high_layers` in `preview_cubemap.wgsl` draws each layer as a sphere
with a bell-shaped density. The length of the ray inside it is summed
in ten steps that crowd together where the ray runs along the layer, so the edge
shows no lines. Sunlight
comes from the sky's tables and the global haze, so a layer stays lit after
sunset below and reddens near the planet's shadow.

Choices of ours, not from a paper: all brightnesses. Airglow and night-shining
clouds are much fainter than daylight, so they are drawn as an eye used to the
dark sees them. The waves and gaps are noise.

Not done: Pluto's twenty thin blue layers, Titan's seasonal collapse of the
detached layer, movement, layers on giants, and an export.
