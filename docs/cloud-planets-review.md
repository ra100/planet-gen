# Clouds compared with real planets

Review of December 2026: the clouds of the Earth-like, dense-atmosphere and
giant presets next to photographs (`reference/`) and published measurements.

## What was wrong and what changed

| World | Before | Now |
| --- | --- | --- |
| Earth-like | Cold fronts ended in straight, evenly white bars, because the drawn template was used as it is | The template is looked up at a point displaced by 230, 110 and 40 km waves; the tail thins and breaks up |
| Earth-like | Layered cloud was one flat white | Optical depth varies within the deck, with the mean kept |
| Dense air | Any pressure had Earth's weather | `dense_air` runs from 0 at 1.5 bar to 1 at 40 bar in the logarithm of the pressure: storms weaken, hurricanes stop above about 6 bar, cloud closes into a deck drawn into streaks |
| Venus | Faint, even streaks | A dark Y, tighter streaks at mid latitudes, brighter polar collars |
| Gas giants | Belts crackled: jets sheared the eddies 11 times more than now, unresolved octaves were not filtered, and the belt colour changed in the middle of a belt | Folded, filtered turbulence, colours numbered per belt, bandlets, festoons, a wake beside the great spot |
| Ice giants | Methane clouds lay about as scratches | Groups of parallel filaments; dark spots have soft edges |

## Measurements

Cloud cover (`cloud_capture SEED 2048`, `scripts/cloud_eval/analyze.py`,
reflectance above 0.1): seed 42 went from 0.404 to 0.396 and seed 7 from 0.408
to 0.400. Mean reflectance went from 0.197 to 0.184 and from 0.191 to 0.180.

Geometric albedo (red, green, blue) from `planet_capture`, against Mallama et
al. (2017):

| Planet | Before | Now | Measured |
| --- | --- | --- | --- |
| Jupiter | 0.52 / 0.51 / 0.42 | 0.50 / 0.50 / 0.42 | 0.50 / 0.54 / 0.44 |
| Saturn | 0.56 / 0.49 / 0.35 | 0.55 / 0.48 / 0.35 | 0.57 / 0.50 / 0.34 |
| Neptune | 0.20 / 0.48 / 0.56 | 0.20 / 0.48 / 0.56 | |

## Sources

- Heavier atmospheres carry heat poleward more easily and have a smaller
  contrast between equator and pole: Kaspi & Showman 2015,
  [arXiv:1407.6349](https://arxiv.org/abs/1407.6349).
- The Y of Venus is an equatorially trapped wave distorted by the wind:
  Peralta et al. 2015, [summary](https://eos.org/research-spotlights/new-atmospheric-wave-may-shape-venuss-clouds).

The pressure range of `dense_air`, the strength of the Y and the look of the
belts were set by eye. They are not simulated.

## Limits

- This review first widened the Hadley cells of all dense air. That was wrong for
  worlds that turn as fast as Earth, where heavier air narrows them. The winds and
  the weather solver now follow the pressure too:
  [plan](plans/2026-12-25-005-feat-wind-pressure-plan.md).
- The haze of Venus and Titan is drawn in the preview only, not exported.
- Checked on software Vulkan. The planet shader grew a little and has not been
  compiled in Chrome on a real GPU.
