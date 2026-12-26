---
title: Hapke light on airless worlds
type: feat
status: completed
date: 2026-12-26
origin: R's idea of 2026-12-25, better rendering from published planetary photometry (first of three steps; auroras and layered atmospheres follow)
---

# Hapke light on airless worlds

Airless ground was lit by the lunar-Lambert mix (McEwen 1991) with a fitted
opposition surge. A globe at quarter phase came out about twice as bright,
against its full phase, as the real Moon.

`rk_regolith_light` in `rocky.wgsl` now follows Hapke's reflectance model:

- two Henyey-Greenstein lobes per grain and the shadow-hiding opposition surge
  (Hapke 1986, 2012);
- light scattered several times between grains (Hapke's H functions). Bright
  colours scatter more, so contrast and hue shift with phase by themselves;
- relief too small to resolve, with its own shadows (Hapke 1984).

| Ground | b | c | B0 | h | mean slope | Source |
|---|---|---|---|---|---|---|
| Lunar maria | 0.26 | 0.08 | 2.0 | 0.05 | 23.4° | Sato et al. 2014 |
| Lunar highlands | 0.23 | 0.37 | 1.7 | 0.08 | 23.4° | Sato et al. 2014 |
| Ice | 0.30 | 0.60 | 0.5 | 0.02 | 16° | Belgacem et al. 2020; width chosen here |

Mercury's published fits (Domingue et al. 1997) lie close to the lunar ones, so
it shares them. The grain albedo is solved from the surface colour, so colours
and the exported albedo stay as they were and full phase keeps its brightness.

Two choices are ours, not from a paper:

- **Exposure.** The real Moon's lit ground is about six times dimmer at quarter
  than at full. `rk_phase_exposure` gives back half of that in stops, as a
  photographer would, which keeps the globe about as bright as before.
- **Full-phase gain** of 1.4 for rock (as before) and 1.3 for ice.

## Check

Brightness of a smooth globe against the Moon's measured phase curve (Allen, as
given by Krisciunas & Schaefer 1991), relative to 10° phase, before the
exposure:

| Phase | Moon | Highlands, new | Old law |
|---|---|---|---|
| 45° | 0.43 | 0.43 | 0.61 |
| 90° | 0.12 | 0.13 | 0.23 |
| 120° | 0.033 | 0.036 | 0.069 |

`regolith_light_gpu_follows_the_moons_phase_curve` holds the shader to it, along
with reciprocity and the colour at full phase. EARTH is identical to the byte.
